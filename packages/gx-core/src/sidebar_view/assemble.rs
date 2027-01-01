//! The top level of the list: which groups are drawn, the Space buttons, the collections, the
//! machine tab counts, and the empty state.
//!
//! SEE-ALSO: the deleted sidebar page's `model.ts` (`createNativeSidebarSnapshot`),
//! collections.ts, empty-state.ts, and space-navigation.ts.

use std::collections::{BTreeMap, BTreeSet};

use super::active_projects::{
    active_projects, ActiveFacts, ActiveGroup, ACTIVE_SPACE_COLOR, ACTIVE_SPACE_ICON,
    ACTIVE_SPACE_ID, ACTIVE_SPACE_LABEL, NO_END,
};
use super::collections::{project_sidebar_collections, CollectionItem, CollectionsState};
use super::daemon_wait::{DaemonWait, TRY_NOW_LABEL};
use super::gbots::bot_stands_at_home;
use super::groups::{group_summary, GroupBuild, GroupKind, GroupPlan};
use super::home_space::{HOME_SPACE_ICON, HOME_SPACE_ID, HOME_SPACE_LABEL};
use super::inputs::{
    effective_sidebar_mode, SidebarHostInputs, SidebarMode, SidebarSettings, SidebarUiState, Stay,
    UnavailableState, LOCAL_MACHINE_ID,
};
use super::placed_chats::{OwnLine, PlacedChats};
use super::projects::ProjectMeta;
use super::space_project_icon::{drawn_icon, first_project, FirstProjectInput};
use super::spaces::{
    resolve_selected_space, selection_shows_project, space_for_group, space_rank_of_project,
    SpaceSelection, SpacesState, OTHER_SPACE_ICON, OTHER_SPACE_ID, OTHER_SPACE_LABEL,
};
use super::view::{
    CollectionView, EmptyState, GroupSummary, GroupView, MachineSummary, MachineTabView, OrderItem,
    OrderKind, SessionRow, ShowAllProjectsRow, SidebarView, SpaceProject, SpaceSavedIcon,
    SpaceView,
};
use crate::keys::{parse_workspace_subgroup_id, MachineId, ProjectKey};

/// Everything the top level reads.
pub(crate) struct AssembleInput<'a> {
    pub(crate) plans: &'a [GroupPlan],
    /// The chats that stand somewhere else than with their project.
    pub(crate) placed: &'a PlacedChats,
    /// The group ids no longer drawn (a folded worktree, another computer's copy of a project),
    /// each with the group that lists its sessions.
    pub(crate) listed_in: &'a BTreeMap<String, String>,
    pub(crate) active_facts: &'a ActiveFacts,
    /// The Ghostex AI chats its one row stands for, by its group (`chief.rs` `one_ghostex_ai_row`).
    pub(crate) ghostex_ai_not_drawn: &'a [(String, std::sync::Arc<SessionRow>)],
    /// The groups only computers left out of the sidebar have (`computers.rs`).
    pub(crate) left_out_groups: &'a BTreeSet<String>,
    pub(crate) computers: Vec<super::computers::ListedComputer>,
    pub(crate) builds: &'a BTreeMap<String, GroupBuild>,
    pub(crate) meta: &'a ProjectMeta,
    pub(crate) ui: &'a SidebarUiState,
    pub(crate) settings: &'a SidebarSettings,
    pub(crate) host: &'a SidebarHostInputs,
    pub(crate) spaces: Option<SpacesState>,
    /// The joined workspaces' Spaces in `spaces`: space id → that workspace's id and name
    /// (`workspaces::joined_space_workspaces`).
    pub(crate) joined_spaces: BTreeMap<String, (String, String)>,
    /// The section's machine shows Spaces (`machine_spaces::spaces_enabled_on`).
    pub(crate) spaces_enabled: bool,
    /// The Space row as it was drawn last (`space_project_icon.rs`).
    pub(crate) previous_spaces: &'a [SpaceView],
    /// Autopilot's rows and mode (`chief.rs` `split_autopilot_rows`).
    pub(crate) autopilot: super::chief::AutopilotSplit,
    pub(crate) collections: CollectionsState,
    /// THIS COMPUTER's first snapshot has arrived, which is what `ready` and the loading and error
    /// branches of the empty state are about on every tab.
    pub(crate) local_machine_loaded: bool,
    /// The ticked tag filters' names, for the empty list's hint.
    pub(crate) tag_filter_labels: Vec<String>,
    /// The badge counts of every machine tab.
    pub(crate) machine_summaries: &'a BTreeMap<MachineId, MachineSummary>,
    /// Whether ANY machine draws a project group. Asked only when the two cheaper inventory tests
    /// both say no, so it is a closure rather than a value.
    pub(crate) any_machine_draws_a_project: &'a dyn Fn() -> bool,
    pub(crate) now_ms: u64,
}

/// Builds the whole list from the groups that were already built, and beside it the projects (with
/// their session groups) it leaves out: the ones the user hid, and the ones without sessions
/// (`show_all_projects_row`). Last, when the Active projects list next changes with the clock alone
/// (`active_projects.rs`); `None` while nothing ends that way. It is no part of the view, because
/// nothing draws it: a session used again moves it, and a moved view redraws the whole sidebar.
pub(crate) fn assemble(input: AssembleInput<'_>) -> (SidebarView, Vec<GroupView>, Option<u64>) {
    let section_key = input.ui.section_key();
    let group_ids: Vec<String> = input
        .plans
        .iter()
        .map(|plan| plan.group_id.clone())
        .collect();
    // Both are asked once per group per Space, so the lookup is a map rather than a scan.
    let mut projects_by_group: BTreeMap<&str, (&str, Option<&str>)> = BTreeMap::new();
    // The bot groups, which only Bots mode draws and no Space shows or counts.
    let mut bot_groups: BTreeSet<&str> = BTreeSet::new();
    let mut bot_runs_today = 0;
    // The home project's group (the computers' homes merged into one with the computers combined, merged.rs), whose header is
    // Main Hub's row (`chief.rs`).
    let mut home_groups: BTreeSet<&str> = BTreeSet::new();
    // Autopilot's supervisor system projects: never drawn as standalone project groups; their
    // sessions are lifted into Main Hub's Autopilot section while Main Hub is on. Nor, while GBots
    // are off here, the GBots another computer sends all the same.
    let mut unlisted_groups: BTreeSet<&str> = BTreeSet::new();
    // GBots' groups, in list order (gbots.rs).
    let mut gbot_groups: Vec<&str> = Vec::new();
    let mut gbot_looks: BTreeMap<&str, &ghostex_gx_protocol::presentation::PresentationGbotsBot> =
        BTreeMap::new();
    // What leads Home (`home_space.rs`): those, and the chats without a project under them.
    let mut at_home: Vec<&str> = Vec::new();
    for plan in input.plans {
        if let Some(project) = &plan.project {
            if project.is_home && plan.kind == GroupKind::Project {
                home_groups.insert(plan.group_id.as_str());
            }
            if (project.is_home || project.is_help_home || project.is_no_project)
                && plan.kind == GroupKind::Project
            {
                at_home.push(plan.group_id.as_str());
            }
            if project.is_autopilot && plan.kind == GroupKind::Project {
                unlisted_groups.insert(plan.group_id.as_str());
            }
            if let Some(gbot) = project
                .gbot
                .as_ref()
                .filter(|_| plan.kind == GroupKind::Project)
            {
                if !input.settings.gbots_enabled {
                    unlisted_groups.insert(plan.group_id.as_str());
                }
                gbot_groups.push(plan.group_id.as_str());
                gbot_looks.insert(plan.group_id.as_str(), gbot);
            }
            projects_by_group.insert(
                plan.group_id.as_str(),
                (
                    project.project_id.as_str(),
                    project
                        .worktree
                        .as_ref()
                        .map(|worktree| worktree.parent_project_id.as_str()),
                ),
            );
            if project.bot_profile.is_some() {
                bot_groups.insert(plan.group_id.as_str());
                bot_runs_today += project.bot_runs_today;
            }
        }
    }
    let project_of_group = |group_id: &str| -> Option<String> {
        projects_by_group
            .get(group_id)
            .map(|(project_id, _)| (*project_id).to_string())
    };
    let parent_project_of_group = |group_id: &str| -> Option<String> {
        projects_by_group
            .get(group_id)
            .and_then(|(_, parent)| *parent)
            .map(str::to_string)
    };
    let collection_id_by_project = input.collections.collection_id_by_project(
        &group_ids,
        &project_of_group,
        &parent_project_of_group,
    );
    // CDXC:Spaces 2026-09-28 WHY:
    // A user-made session group has no project of its own, and the ported rule showed such a group
    // only in Other, so New Group and Move to New Group looked like they did nothing in any Space.
    // It is filed under the project it was made in: it shows, counts and reveals in that project's
    // Space.
    let in_home = |group_id: &str| {
        at_home.contains(&group_id)
            || owner_project_group_id(group_id)
                .is_some_and(|owner| at_home.contains(&owner.as_str()))
    };
    let gbot_at_home = |project_id: &str, collection_id: Option<&str>| {
        let spaces = input.spaces.as_ref();
        spaces.is_none_or(|spaces| bot_stands_at_home(spaces, project_id, collection_id))
    };
    let space_project_of_project = |group_id: &str| -> Option<SpaceProject> {
        let (project_id, parent_project_id) =
            projects_by_group.get(group_id).copied().or_else(|| {
                let (project, _) = parse_workspace_subgroup_id(group_id)?;
                projects_by_group
                    .get(project.to_sidebar_group_id().as_str())
                    .copied()
            })?;
        let collection_id = collection_id_by_project.get(project_id).cloned();
        let owner = owner_project_group_id(group_id);
        let is_gbot = gbot_groups.contains(&owner.as_deref().unwrap_or(group_id));
        Some(SpaceProject {
            project_id: project_id.to_string(),
            parent_project_id: parent_project_id.map(str::to_string),
            at_home: in_home(group_id)
                || is_gbot && gbot_at_home(project_id, collection_id.as_deref()),
            collection_id,
            moved_to: None,
        })
    };
    // A chat's own line is in its project's Space until it is taken to another.
    let space_project_of_group = |group_id: &str| -> Option<SpaceProject> {
        let Some(own) = input.placed.own_line(group_id) else {
            return space_project_of_project(group_id);
        };
        let moved_to = own.is.space.as_ref().zip(input.spaces.as_ref());
        Some(SpaceProject {
            at_home: false,
            moved_to: moved_to.and_then(|(space, spaces)| spaces.id_of(space)),
            ..space_project_of_project(&own.home)?
        })
    };
    // Whether a group's sessions count toward the Space and computer tab dots (hidden projects
    // and hidden collections don't, `counts_toward_dots`).
    let counts_here = |group_id: &str| {
        counts_toward_dots(
            input.ui,
            &section_key,
            group_id,
            space_project_of_group(group_id)
                .and_then(|project| project.collection_id)
                .as_deref(),
        )
    };
    let bots_mode = effective_sidebar_mode(input.settings, input.ui) == SidebarMode::Bots;
    // The rail's GBots space: only the bots (gbots.rs).
    let gbots_mode = effective_sidebar_mode(input.settings, input.ui) == SidebarMode::Gbots;
    // Autopilot's list: only the Ghostex AI entry, which holds nothing but Autopilot's rows then
    // (`chief.rs` `split_autopilot_rows`).
    let autopilot_mode = input.autopilot.mode;
    let is_bot_group = |group_id: &str| bot_groups.contains(group_id);
    let is_gbot_group = |group_id: &str| gbot_groups.contains(&group_id);
    let is_unlisted_group = |group_id: &str| {
        unlisted_groups.contains(group_id)
            || owner_project_group_id(group_id)
                .is_some_and(|owner| unlisted_groups.contains(owner.as_str()))
    };

    // A section has a Space row only when its machine has Spaces on and its daemon published a
    // Space document at all; an older daemon has no Spaces and is never filtered.
    let spaces_document = input.spaces.clone().filter(|_| input.spaces_enabled);
    let spaces_state = spaces_document.clone().unwrap_or_default();
    let selection = spaces_document.as_ref().map(|state| {
        resolve_selected_space(
            state,
            input
                .ui
                .collapse
                .selected_space_by_section
                .get(&section_key)
                .map(String::as_str),
            input.settings.active_projects,
            input.ui.show_hidden,
        )
    });
    // Active projects (active_projects.rs): the projects whose rows keep them active now, by
    // their own project group (a user-made session group's rows count for its project), and the
    // project holding the session open now. `active_until_ms` is when the list next changes with
    // the clock alone.
    let active_projects_on = input.settings.active_projects && selection.is_some();
    let mut active_owners: BTreeSet<String> = BTreeSet::new();
    let mut active_until_ms: Option<u64> = None;
    // Those that are in it only while the user swipes past in Flow (`OpenedLast`).
    let mut passing: BTreeSet<String> = BTreeSet::new();
    if active_projects_on {
        let mut groups: Vec<ActiveGroup<'_>> = Vec::new();
        for plan in input.plans {
            if is_unlisted_group(&plan.group_id) {
                continue;
            }
            let Some(build) = input.builds.get(&plan.group_id) else {
                continue;
            };
            let owner =
                owner_project_group_id(&plan.group_id).unwrap_or_else(|| plan.group_id.clone());
            let opened = &input.ui.opened_last;
            let here = opened.here(build.contains_focused_session(), build.core.is_active);
            match opened.stay(&owner, &build.store_rows, here) {
                Stay::Yes => _ = active_owners.insert(owner.clone()),
                Stay::Passing => _ = passing.insert(owner.clone()),
                Stay::No => {}
            }
            let rows = build.store_rows.iter().map(|it| it.row.as_ref());
            let not_drawn = input.ghostex_ai_not_drawn.iter();
            let not_drawn = not_drawn.filter(|(group, _)| *group == plan.group_id);
            groups.push(ActiveGroup {
                owner,
                rows: rows.chain(not_drawn.map(|(_, row)| row.as_ref())).collect(),
                gbot: gbot_looks.get(plan.group_id.as_str()).copied(),
            });
        }
        // A worktree or another computer's copy is listed in its project's group.
        let group_of = |project: &ProjectKey| {
            let mut group_id = project.to_sidebar_group_id();
            for _ in 0..2 {
                if let Some(listed_in) = input.listed_in.get(&group_id) {
                    group_id.clone_from(listed_in);
                }
            }
            group_id
        };
        let found = active_projects(&groups, input.active_facts, &group_of, input.now_ms);
        for (owner, ends) in found.until {
            if active_owners.insert(owner) && ends != NO_END {
                active_until_ms = Some(active_until_ms.map_or(ends, |known| known.min(ends)));
            }
        }
    }
    passing.retain(|owner| !active_owners.contains(owner));
    let group_is_active = |group_id: &str| {
        let owner = owner_project_group_id(group_id);
        let owner = owner.as_deref().unwrap_or(group_id);
        active_owners.contains(owner) || passing.contains(owner)
    };
    // Hermes' bots and Autopilot system projects belong to no Space.
    let shows_group = |selection: &SpaceSelection, group_id: &str| -> bool {
        if is_bot_group(group_id) || is_unlisted_group(group_id) {
            return false;
        }
        if selection.is_active_projects() {
            return group_is_active(group_id);
        }
        // The setting "Show on all spaces": Ghostex AI is first in every Space, not only at Home.
        if input.settings.chief_show_on_all_spaces && home_groups.contains(group_id) {
            return true;
        }
        let project = space_project_of_group(group_id);
        selection_shows_project(selection, &spaces_state, project.as_ref())
    };

    // The group that owns the focused row, in section order.
    let active_group_id = group_ids.iter().find(|group_id| {
        input
            .builds
            .get(*group_id)
            .is_some_and(GroupBuild::contains_focused_session)
    });
    let active_space_id = match (&selection, active_group_id) {
        (Some(selection), Some(group_id))
            if !is_bot_group(group_id) && !is_unlisted_group(group_id) =>
        {
            let project = space_project_of_group(group_id);
            Some(space_for_group(&spaces_state, selection, project.as_ref()))
        }
        _ => None,
    };

    let mut spaces: Vec<SpaceView> = Vec::new();
    if let Some(selection) = &selection {
        // A hidden Space is off the row until Show hidden is on, then drawn dimmed
        // (CDXC:Spaces 2026-11-21 in spaces.rs `Space::shown`).
        let first_projects = FirstProjectInput {
            plans: input.plans,
            collections: &input.collections,
            section_key: &section_key,
            ui: input.ui,
            settings: input.settings,
            host: input.host,
            previous: input.previous_spaces,
            project_of_group: &project_of_group,
            parent_project_of_group: &parent_project_of_group,
        };
        let mut rows: Vec<SpaceView> = spaces_state
            .ordered()
            .into_iter()
            .filter(|space| space.shown(input.ui.show_hidden))
            .map(|space| {
                let first_project = space
                    .icon_choice()
                    .first_project
                    .then(|| {
                        let view = SpaceSelection::Space(space.space_id.clone());
                        first_project(&first_projects, &space.space_id, &|group_id| {
                            shows_group(&view, group_id)
                        })
                    })
                    .flatten();
                let (icon, logo) = drawn_icon(space, first_project.as_ref());
                SpaceView {
                    id: space.space_id.clone(),
                    name: space.name.clone(),
                    icon,
                    color: space.color.clone(),
                    hidden: space.hidden,
                    muted: space.muted,
                    joined_workspace: input.joined_spaces.get(&space.space_id).cloned(),
                    logo,
                    first_project,
                    saved_icon: SpaceSavedIcon {
                        icon: space.icon.clone(),
                        logo: space.logo.clone(),
                        icon_source: space.icon_source.clone(),
                    },
                    ..SpaceView::default()
                }
            })
            .collect();
        // Other closes the row, after every Space a joined workspace's included, in the order the
        // row draws them, so a swipe walks them as shown (CDXC:Workspaces 2026-11-26 in
        // gx-protocol side_state.rs).
        rows.push(SpaceView {
            id: OTHER_SPACE_ID.to_string(),
            name: OTHER_SPACE_LABEL.to_string(),
            icon: OTHER_SPACE_ICON.to_string(),
            color: String::new(),
            ..SpaceView::default()
        });
        // The Active projects star is left of every Space, and Home leads the row.
        if active_projects_on {
            rows.insert(
                0,
                SpaceView {
                    id: ACTIVE_SPACE_ID.to_string(),
                    name: ACTIVE_SPACE_LABEL.to_string(),
                    icon: ACTIVE_SPACE_ICON.to_string(),
                    color: ACTIVE_SPACE_COLOR.to_string(),
                    ..SpaceView::default()
                },
            );
        }
        rows.insert(
            0,
            SpaceView {
                id: HOME_SPACE_ID.to_string(),
                name: HOME_SPACE_LABEL.to_string(),
                icon: HOME_SPACE_ICON.to_string(),
                color: String::new(),
                ..SpaceView::default()
            },
        );
        for row in &mut rows {
            let view = if row.id == OTHER_SPACE_ID {
                SpaceSelection::Other
            } else if row.id == HOME_SPACE_ID {
                SpaceSelection::Home
            } else if row.id == ACTIVE_SPACE_ID {
                SpaceSelection::Active
            } else {
                SpaceSelection::Space(row.id.clone())
            };
            let mut session_ids: BTreeSet<&str> = BTreeSet::new();
            // Each session once, under its most urgent state (`TileStatus`, CDXC:Spaces 2026-11-20).
            let mut counts = MachineSummary::default();
            for group_id in group_ids
                .iter()
                .filter(|group_id| shows_group(&view, group_id))
                .filter(|group_id| counts_here(group_id))
            {
                let Some(build) = input.builds.get(group_id) else {
                    continue;
                };
                for session in &build.store_rows {
                    if !session_ids.insert(session.row.sidebar_session_id.as_str()) {
                        continue;
                    }
                    counts.count_row(session);
                    row.muted_waiting += usize::from(session.row.waits_muted());
                }
            }
            // The Hermes button is the selected slot while Bots is showing.
            row.selected = !bots_mode && !autopilot_mode && selection.space_id() == row.id;
            row.contains_active_session = active_space_id.as_deref() == Some(row.id.as_str());
            // CDXC:Spaces 2026-10-21 DECISION:
            // User: "if a space is active please don't show the dots under it's space button". The Space being shown has its sessions on screen, so only the other Spaces carry status counts.
            if !row.selected {
                row.working_count = counts.working_count;
                row.attention_count = counts.attention_count;
                row.background_work_count = counts.background_work_count;
                row.question_count = counts.question_count;
                row.approval_count = counts.approval_count;
                row.failed_count = counts.failed_count;
            }
        }
        spaces = rows;
    }

    // CDXC:Sidebar 2026-10-31 DECISION:
    // User (Q851, issue #359, "show all row"): `sidebarHideProjectsWithoutSessions` leaves out a project with no open session of any kind (working, idle, asleep, parked or snoozed, its session groups' included), with a Show all projects row at the end of the list that turns the full list back on until it is clicked again. The project open now always stays. Tag filters don't count here: a project they empty is the filter's business.
    let hiding_on = input.settings.hide_projects_without_sessions && !bots_mode && !autopilot_mode;
    let projects_with_sessions: BTreeSet<String> = if hiding_on {
        input
            .plans
            .iter()
            .filter(|plan| {
                input
                    .builds
                    .get(&plan.group_id)
                    .is_some_and(|build| !build.store_rows.is_empty())
            })
            .map(|plan| {
                owner_project_group_id(&plan.group_id).unwrap_or_else(|| plan.group_id.clone())
            })
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut empty_projects = 0usize;
    let mut groups: Vec<GroupView> = Vec::new();
    // Drawn as only their header whatever the user left them at.
    let picked = selection.as_ref();
    let mut folded = match picked.is_some_and(SpaceSelection::is_active_projects) {
        true => passing.clone(),
        false => BTreeSet::new(),
    };
    let mut left_out: Vec<GroupView> = Vec::new();
    for plan in input.plans {
        if is_unlisted_group(&plan.group_id) || input.left_out_groups.contains(&plan.group_id) {
            continue;
        }
        let Some(build) = input.builds.get(&plan.group_id) else {
            continue;
        };
        if autopilot_mode {
            if home_groups.contains(plan.group_id.as_str()) && !build.tag_filtered_out {
                groups.push(GroupView {
                    core: build.core.clone(),
                    collection_color: None,
                    collection_id: None,
                    space_project: None,
                    holds_active_session_group: false,
                    only_coordinator: None,
                    nothing_to_unfold: false,
                });
            }
            continue;
        }
        // In All GBots no Space or hiding of projects without sessions applies (gbots.rs).
        if gbots_mode && is_gbot_group(&plan.group_id) {
            if !build.tag_filtered_out {
                groups.push(GroupView {
                    core: build.core.clone(),
                    collection_color: None,
                    collection_id: None,
                    space_project: None,
                    holds_active_session_group: false,
                    only_coordinator: None,
                    nothing_to_unfold: false,
                });
            }
            continue;
        }
        if gbots_mode || is_bot_group(&plan.group_id) != bots_mode {
            continue;
        }
        if let Some(selection) = selection.as_ref().filter(|_| !bots_mode) {
            if !shows_group(selection, &plan.group_id) {
                continue;
            }
        }
        let view = || GroupView {
            core: build.core.clone(),
            collection_color: None,
            collection_id: project_of_group(&plan.group_id)
                .and_then(|project_id| collection_id_by_project.get(&project_id).cloned()),
            space_project: space_project_of_group(&plan.group_id),
            holds_active_session_group: false,
            only_coordinator: None,
            nothing_to_unfold: false,
        };
        if !input.ui.show_hidden && input.ui.hidden_items.hides_group(&plan.group_id) {
            left_out.push(view());
            continue;
        }
        let is_hidden_line = plan.lane.as_ref().is_some_and(|(lane, _)| lane.hidden);
        if is_hidden_line && !input.ui.show_hidden {
            continue;
        }
        // Ask Ghostex AI's project is drawn only while it holds a chat: as Main Hub while Main Hub
        // is off, and never once its chats are listed in Main Hub (CDXC:Chief 2026-11-19 in
        // server/src/chief/home.rs, `chief.rs` `lift_into_home`).
        if plan.kind == GroupKind::Project
            && plan
                .project
                .as_ref()
                .is_some_and(|project| project.is_help_home)
            && build.store_rows.is_empty()
        {
            continue;
        }
        if is_empty_no_project(plan, &input) {
            continue;
        }
        // Not `Stay`'s business, nor the Show all projects row's: in Flow an open worker is in its
        // folder's project, but the list draws it under the chat that started it.
        if !input.ui.show_hidden && is_empty_worker_folder(plan, &input) {
            left_out.push(view());
            continue;
        }
        // The home group is Main Hub's row: it stays with no loose sessions.
        if hiding_on
            && plan.project.is_some()
            && !home_groups.contains(plan.group_id.as_str())
            && !is_gbot_group(&plan.group_id)
            && !projects_with_sessions.contains(&plan.group_id)
        {
            let here = build.core.is_active;
            let opened = &input.ui.opened_last;
            match opened.stay(&plan.group_id, &build.store_rows, here) {
                Stay::Yes => {}
                _ if input.ui.show_all_projects => empty_projects += usize::from(!here),
                Stay::Passing => _ = folded.insert(plan.group_id.clone()),
                Stay::No => {
                    empty_projects += 1;
                    left_out.push(view());
                    continue;
                }
            }
        }
        if build.tag_filtered_out {
            continue;
        }
        groups.push(view());
    }

    // A session group is drawn as part of its project, so it is left out of the list while that
    // project is collapsed. The group itself stays built, so a reveal still finds it and opens
    // the project (reveal.rs).
    let rendered_ids: Vec<String> = groups
        .iter()
        .map(|group| group.core.group_id.clone())
        .filter(|group_id| !owner_folded(group_id, input.ui, &folded))
        .collect();
    fold_hidden_group_summaries(&mut groups, input.ui, &folded);
    for group in &mut groups {
        if folded.contains(&group.core.group_id) && !group.core.collapsed {
            let mut core = (*group.core).clone();
            core.collapsed = true;
            group.core = std::sync::Arc::new(core);
        }
    }
    mark_inactive_projects(&mut groups);
    mark_only_coordinators(&mut groups, input.ui);
    mark_projects_holding_active_session_group(&mut groups);
    let mut collections: Vec<CollectionView> = Vec::new();
    let mut order: Vec<OrderItem> = Vec::new();
    // Collections group projects; the bots are one flat list.
    // What Home has leads every list and belongs to no collection: Ghostex AI (with its session
    // groups), then the chats without a project.
    let mut leading = at_home.clone();
    leading.sort_by_key(|group_id| !home_groups.contains(group_id));
    let home_ids: Vec<String> = leading
        .iter()
        .flat_map(|home| {
            let of_home = |group_id: &&String| {
                group_id.as_str() == *home
                    || owner_project_group_id(group_id).as_deref() == Some(*home)
            };
            let mut ids: Vec<String> = rendered_ids.iter().filter(of_home).cloned().collect();
            ids.sort_by_key(|group_id| group_id != home);
            ids
        })
        .collect();
    for group_id in &home_ids {
        order.push(OrderItem {
            kind: OrderKind::Project,
            id: group_id.clone(),
        });
    }
    let gbots = if gbots_mode {
        gbots_section(&rendered_ids, &gbot_groups, &gbot_looks, &groups, input.ui)
    } else {
        Vec::new()
    };
    for section in &gbots {
        // A folded department hides its bots' rows from the walk too.
        let drawn = section
            .pinned_group_ids
            .iter()
            .chain(section.loose_group_ids.iter())
            .chain(
                section
                    .departments
                    .iter()
                    .filter(|department| !department.collapsed)
                    .flat_map(|department| department.group_ids.iter()),
            );
        order.extend(drawn.map(|group_id| OrderItem {
            kind: OrderKind::Project,
            id: group_id.clone(),
        }));
    }
    let mut rendered_ids: Vec<String> = rendered_ids
        .into_iter()
        .filter(|group_id| !in_home(group_id) && !(gbots_mode && is_gbot_group(group_id)))
        .collect();
    let own_lines: Vec<(OrderItem, &OwnLine)> = rendered_ids
        .iter()
        .filter_map(|group_id| {
            let item = OrderItem {
                kind: OrderKind::Project,
                id: group_id.clone(),
            };
            Some((item, input.placed.own_line(group_id)?))
        })
        .collect();
    rendered_ids.retain(|group_id| input.placed.own_line(group_id).is_none());
    let above_projects = order.len();
    // Active projects is one flat list in Space order: the Spaces row's order, Other last, and each
    // Space's own project order inside it (a stable sort keeps the list's order, and a session
    // group stays right after its project). No collection folds it.
    let active_view = !bots_mode
        && !autopilot_mode
        && selection
            .as_ref()
            .is_some_and(SpaceSelection::is_active_projects);
    if active_view {
        let rank = |group_id: &String| {
            let owner = owner_project_group_id(group_id).unwrap_or_else(|| group_id.clone());
            let project = space_project_of_group(&owner);
            space_rank_of_project(&spaces_state, project.as_ref())
        };
        rendered_ids.sort_by_cached_key(rank);
    }
    let collection_items = if bots_mode || autopilot_mode || active_view {
        rendered_ids
            .iter()
            .map(|group_id| CollectionItem::Project {
                group_id: group_id.clone(),
            })
            .collect()
    } else {
        project_sidebar_collections(
            &rendered_ids,
            &input.collections,
            &project_of_group,
            &parent_project_of_group,
        )
    };
    // A collection draws its projects' session groups under them (the desktop's
    // session_group_tree.rs), so they join the collection's ids right after their project instead
    // of standing at the top level: everything that walks the list in drawn order (the rows, the
    // next/previous session, slots, the close successor) then meets them where they are drawn.
    let session_groups_of = |project: &str| {
        rendered_ids
            .iter()
            .filter(|group_id| owner_project_group_id(group_id).as_deref() == Some(project))
            .cloned()
            .collect::<Vec<_>>()
    };
    let nested_session_groups: BTreeSet<String> = collection_items
        .iter()
        .filter_map(|item| match item {
            CollectionItem::Collection { group_ids, .. } => Some(group_ids),
            CollectionItem::Project { .. } => None,
        })
        .flatten()
        .flat_map(|project| session_groups_of(project))
        .collect();
    let mut hidden_collection_group_ids: BTreeSet<String> = BTreeSet::new();
    for item in collection_items {
        match item {
            CollectionItem::Project { group_id } => {
                if nested_session_groups.contains(&group_id) {
                    continue;
                }
                order.push(OrderItem {
                    kind: OrderKind::Project,
                    id: group_id,
                })
            }
            CollectionItem::Collection {
                collection,
                group_ids,
            } => {
                let group_ids: Vec<String> = group_ids
                    .into_iter()
                    .flat_map(|project| {
                        let session_groups = session_groups_of(&project);
                        std::iter::once(project).chain(session_groups)
                    })
                    .collect();
                let storage_id = format!("{section_key}:{}", collection.collection_id);
                if !input.ui.show_hidden && input.ui.hidden_items.hides_collection(&storage_id) {
                    hidden_collection_group_ids.extend(group_ids);
                    continue;
                }
                for group in &mut groups {
                    if group_ids.contains(&group.core.group_id) {
                        group.collection_color = Some(collection.color.clone());
                    }
                }
                let sessions: Vec<_> = collection_groups(&groups, &group_ids)
                    .flat_map(|group| group.core.sessions.clone())
                    .collect();
                let summary = group_summary(&sessions);
                collections.push(CollectionView {
                    collection_id: collection.collection_id.clone(),
                    storage_id,
                    title: collection.title.clone(),
                    color: collection.color.clone(),
                    group_ids,
                    collapsed: input
                        .ui
                        .collapse
                        .collapsed_collections
                        .contains(&format!("{section_key}:{}", collection.collection_id)),
                    contains_active_session: sessions.iter().any(|session| session.is_focused),
                    working_count: summary.working_count,
                    attention_count: summary.attention_count,
                    background_work_count: summary.background_work_count,
                    question_count: summary.question_count,
                    approval_count: summary.approval_count,
                    awake_count: summary.awake_count,
                });
                order.push(OrderItem {
                    kind: OrderKind::Collection,
                    id: collection.collection_id,
                });
            }
        }
    }

    if !own_lines.is_empty() {
        let group_of = groups
            .iter()
            .filter(|_| !active_view)
            .filter_map(|group| Some((group.core.group_id.clone(), group.collection_id.clone()?)))
            .collect();
        let projects = order.split_off(above_projects);
        order.extend(input.placed.put_among(projects, own_lines, &group_of));
    }

    let hide_project_icons = !bots_mode
        && !autopilot_mode
        && !gbots_mode
        && matches!(&selection, Some(SpaceSelection::Space(space_id))
            if spaces_state
                .spaces
                .get(space_id)
                .is_some_and(|space| space.icon_choice().first_project));

    let mut machine_summary = MachineSummary::default();
    for build in group_ids
        .iter()
        .filter(|group_id| !is_unlisted_group(group_id))
        .filter(|group_id| counts_here(group_id))
        .filter_map(|group_id| input.builds.get(group_id))
    {
        // A coordinator's thread on another computer counts on that computer's tab.
        for session in build
            .store_rows
            .iter()
            .filter(|session| !session.row.is_borrowed_thread())
        {
            machine_summary.count_row(session);
        }
    }
    // The selected machine's tab draws the counts of the list just built; every other tab draws the
    // ones counted off the store, which is the same number by another route. The one-list sidebar
    // has no machine tabs (`merged.rs`).
    let machines: Vec<MachineTabView> = input
        .host
        .machines
        .iter()
        // Separate by machine keeps its tabs while Active projects merges the list.
        .filter(|_| !input.host.merge_machines || input.settings.separate_by_machine)
        .map(|machine| {
            let counts = if machine.machine_id == input.ui.selected_machine_id {
                machine_summary
            } else {
                input
                    .machine_summaries
                    .get(&machine_key(&machine.machine_id))
                    .copied()
                    .unwrap_or_default()
            };
            MachineTabView {
                id: machine.machine_id.clone(),
                label: machine.label.clone(),
                state: machine.state.clone(),
                message: machine.message.clone(),
                working_count: counts.working_count,
                attention_count: counts.attention_count,
                background_work_count: counts.background_work_count,
                question_count: counts.question_count,
                approval_count: counts.approval_count,
                failed_count: counts.failed_count,
            }
        })
        .collect();

    let view = SidebarView {
        // `state.hasReceivedSnapshot` is this computer's, whichever machine tab is selected, and
        // the host's unavailable clock stands in for it once it has been seen down.
        ready: input.local_machine_loaded || input.host.unavailable.since_ms.is_some(),
        // This computer always, and a remote machine while the host feeds its presentation into
        // the store. A tab this says `false` for keeps whatever the caller drew.
        supported: input.host.feeds(&input.ui.selected_machine_id),
        selected_machine_id: input.ui.selected_machine_id.clone(),
        machines,
        scroll_scope: format!(
            "{}|{}",
            input.ui.selected_machine_id,
            match &selection {
                _ if bots_mode => "bots",
                _ if autopilot_mode => "autopilot",
                _ if gbots_mode => "gbots",
                Some(selection) => selection.space_id(),
                None => "all",
            }
        ),
        machine: machine_summary,
        spaces_enabled: selection.is_some(),
        spaces,
        hide_project_icons,
        bots_enabled: input.settings.bots_enabled,
        bots_mode,
        autopilot_available: input.autopilot.available,
        autopilot_mode,
        autopilot_counts: input.autopilot.counts,
        gbots_mode,
        // Bot automations is Hermes' cron feed.
        automations_row: bots_mode && input.settings.bot_automations_enabled,
        automations_today: bot_runs_today,
        groups,
        collections,
        order,
        machine_notice: super::machine_connection::machine_notice(
            input.host.machine(&input.ui.selected_machine_id),
            input.ui,
        ),
        hidden_collection_group_ids,
        gbots,
        // Filled by the caller from the store (`chief.rs`).
        chiefs: Vec::new(),
        home_headers: Vec::new(),
        machines_with_home: Vec::new(),
        // Filled by the caller from the merge (`merged.rs`).
        project_copies: Default::default(),
        merged_project_rows: Vec::new(),
        computers: input.computers.clone(),
        active_facts: Default::default(),
        rows_wait_until_ms: None,
        show_all_projects_row: (empty_projects > 0).then_some(ShowAllProjectsRow {
            empty_projects,
            showing: input.ui.show_all_projects,
        }),
        empty_state: {
            let empty = empty_state(&input, selection.as_ref(), empty_projects);
            // Bots changes only the copy of a loaded, empty list; loading and a load failure read
            // the same in both modes.
            if bots_mode && !empty.loading && !empty.error {
                EmptyState {
                    copy: "No Hermes profiles found.".to_string(),
                    ..EmptyState::default()
                }
            } else {
                empty
            }
        },
    };
    (view, left_out, active_until_ms)
}

/// `createNativeEmptyState`.
/// Whether `plan` is the No project section with nothing in it, its session groups' included.
///
/// CDXC:Projects 2026-12-27 DECISION:
/// User: "let's please not show "No Project" session if there's no sessions inside it". The section comes with its first session and goes with its last one, whatever Hide projects without sessions says, and the Show all projects row doesn't count it. New Chat in the sidebar's menu and a new chat's No project pill start one. The phone's list does the same (src/components/sessions/drawerModel.ts). Supersedes Q5283 A (2026-11-27), under which it always showed.
fn is_empty_no_project(plan: &GroupPlan, input: &AssembleInput<'_>) -> bool {
    let is_no_project = |plan: &GroupPlan| {
        plan.project
            .as_ref()
            .is_some_and(|project| project.is_no_project)
    };
    plan.kind == GroupKind::Project && is_no_project(plan) && !holds_sessions(plan, input)
}

/// Whether `plan` is a folder only an agent's worker made a project, with no chat listed in it.
///
/// CDXC:Projects 2026-12-30 DECISION:
/// User, asked whether a chat an agent starts in another folder should be listed under the chat that started it: "Yes, under the chat that started it" (Q3762: "No more projects you never added. Such a chat keeps its own folder for Files and Changes."). The worker already moves under the chat that started it (thread_fold.rs), so its folder's project, which gxserver marks when it makes it (server/src/agents/worker_folders.rs), is left out of every list while no chat is listed in it, and the Show all projects row doesn't count it. A project the user added, pinned or started a chat in is theirs and stays; so does what Ghostex AI starts and a `--standalone` chat's. A folded worktree or another copy of the repository that is the user's keeps the entry. Show hidden draws it.
/// SEE-ALSO: apps/mobile/app/src/contract/grouping.ts `leaveOutWorkerFolders` (the phone's twin).
fn is_empty_worker_folder(plan: &GroupPlan, input: &AssembleInput<'_>) -> bool {
    plan.kind == GroupKind::Project && plan.is_worker_folder() && !holds_sessions(plan, input)
}

/// Whether a project's group or one of its session groups lists a session.
fn holds_sessions(plan: &GroupPlan, input: &AssembleInput<'_>) -> bool {
    input.plans.iter().any(|other| {
        (other.group_id == plan.group_id
            || owner_project_group_id(&other.group_id).as_deref() == Some(plan.group_id.as_str()))
            && input
                .builds
                .get(&other.group_id)
                .is_some_and(|build| !build.store_rows.is_empty())
    })
}

fn empty_state(
    input: &AssembleInput<'_>,
    selection: Option<&SpaceSelection>,
    empty_projects: usize,
) -> EmptyState {
    let is_local = input.ui.selected_machine_id == LOCAL_MACHINE_ID;
    // Adding a project needs somewhere to add it: this computer always, a remote machine while its
    // connection is up. That is a fact of the remote transport, which is why it comes from the host
    // rather than from the store.
    let can_add_project = is_local
        || input
            .host
            .machine(&input.ui.selected_machine_id)
            .is_some_and(super::inputs::MachineTabInput::is_connected);
    if !is_local && !can_add_project {
        // A machine tab that is not connected never says "No projects": its `machine_notice`
        // explains the connection instead.
        return EmptyState::default();
    }
    // `unavailable` is the local placeholder group, so the loading and waiting branches are this
    // computer's on every tab.
    let unavailable = !input.local_machine_loaded;
    // CDXC:ServerDaemon 2026-10-28 WHY:
    // A service that cannot start (its port taken, an exit right after starting) used to leave
    // "Loading sessions…" up for the three-minute start patience with the reason only in a log.
    // Once the app knows why, the sidebar says so here, at once, with a button that starts it again.
    if let Some(reason) = input
        .host
        .start_failure
        .as_deref()
        .filter(|reason| unavailable && !reason.trim().is_empty())
    {
        return EmptyState {
            loading: false,
            error: true,
            can_add_project,
            copy: super::daemon_wait::SERVICE_START_FAILED_TITLE.to_string(),
            detail: reason.trim().to_string(),
            action_label: super::daemon_wait::TRY_AGAIN_LABEL.to_string(),
            ..EmptyState::default()
        };
    }
    let wait = unavailable.then(|| DaemonWait::at(input.host.unavailable, input.now_ms));
    let error = wait.is_some_and(|wait| wait != DaemonWait::Skeleton);
    let loading = wait == Some(DaemonWait::Skeleton);
    if let Some(wait) = wait.filter(|_| error) {
        let (copy, detail) = wait.copy();
        return EmptyState {
            loading,
            error,
            can_add_project,
            copy: copy.to_string(),
            detail: detail.to_string(),
            // Nothing is wrong while Ghostex is still starting, so there is nothing to retry.
            action_label: if wait == DaemonWait::Starting {
                String::new()
            } else {
                TRY_NOW_LABEL.to_string()
            },
            ..EmptyState::default()
        };
    }
    // `hasKnownSidebarProjectInventory` reads `workspaceGroupIds`, which spans every machine, so a
    // user whose only projects are on a remote machine is not shown first-run copy.
    let known = input.meta.project_settings_count > 0
        || input.host.recent_project_count > 0
        || !input.plans.is_empty()
        || (input.any_machine_draws_a_project)();
    if known
        && input.ui.selected_tag_filters.is_empty()
        && input.computers.iter().any(|computer| computer.hidden)
    {
        let none = input.computers.iter().all(|computer| computer.hidden);
        return EmptyState {
            loading,
            error,
            can_add_project,
            copy: match none {
                true => "No computer is picked.",
                false => "Nothing on the computers shown here.",
            }
            .to_string(),
            detail: "Choose them in Sort & Filter > Computers".to_string(),
            ..EmptyState::default()
        };
    }
    // CDXC:Sidebar 2026-10-31 DECISION:
    // User (Q853, issue #359, "hint and heading"): a tag filter that matches nothing says what happened and how to tag a session, with a Clear filter button, instead of reading "No projects". The reporter: "A short hint in the empty filter result ("No sessions tagged X. Right-click a session > Tag As") would help."
    if known && !input.ui.selected_tag_filters.is_empty() {
        return EmptyState {
            loading,
            error,
            can_add_project,
            copy: format!(
                "No sessions tagged {}.",
                input.tag_filter_labels.join(" or ")
            ),
            detail: "Right-click a session > Tag As".to_string(),
            clear_tag_filters: input.ui.selected_tag_filters.clone(),
            ..EmptyState::default()
        };
    }
    let copy = if !known {
        "No projects added yet."
    } else if empty_projects > 0 {
        "No projects with sessions."
    } else if selection.is_some_and(SpaceSelection::is_active_projects) {
        return EmptyState {
            loading,
            error,
            can_add_project,
            copy: "Nothing active right now.".to_string(),
            detail: "A project shows here while an agent works or waits in it, and for 8 hours after you last used it.".to_string(),
            ..EmptyState::default()
        };
    } else if selection.is_some_and(SpaceSelection::is_home) {
        "No chats without a project."
    } else if selection.is_some_and(|selection| !selection.is_other()) {
        "No projects in this Space."
    } else {
        "No projects"
    };
    EmptyState {
        loading,
        error,
        can_add_project,
        copy: copy.to_string(),
        ..EmptyState::default()
    }
}

/// The next host time the empty state's waiting copy moves on its own, while this computer has not
/// loaded.
pub(crate) fn empty_state_deadline_ms(
    local_machine_loaded: bool,
    unavailable: UnavailableState,
    now_ms: u64,
) -> Option<u64> {
    (!local_machine_loaded)
        .then(|| DaemonWait::next_change_ms(unavailable, now_ms))
        .flatten()
}

/// The project group that owns a user-made session group, `None` for any other group. The
/// renderers draw a session group inside its project's block, so it folds with the project.
pub fn owner_project_group_id(group_id: &str) -> Option<String> {
    parse_workspace_subgroup_id(group_id).map(|(project, _)| project.to_sidebar_group_id())
}

/// Whether a group's sessions count toward the Space and machine tab dots: not while its project
/// is hidden (its session groups with it) or the collection it is filed in is hidden in this
/// section (`section_key`, the machine's), unless Show hidden draws hidden items again.
/// `collection_id` is the collection the group's project is filed in, a worktree's by its parent.
///
/// CDXC:Sidebar 2026-11-17 DECISION:
/// User: "pls make hidden projects not show dots on the space or machine that they're a part of", then "unless show hidden is enabled then they do show". A hidden project's sessions add nothing to any Space dot or computer tab dot; unhiding it, or turning Show hidden on, counts them again. Then, asked about hidden collections: "Yes, do hidden collections too, the same way (including the other computer tabs)", so a hidden collection's projects count the same as hidden ones.
pub(crate) fn counts_toward_dots(
    ui: &SidebarUiState,
    section_key: &str,
    group_id: &str,
    collection_id: Option<&str>,
) -> bool {
    if ui.show_hidden {
        return true;
    }
    let hidden = &ui.hidden_items;
    let project_hidden = hidden.hides_group(group_id)
        || owner_project_group_id(group_id).is_some_and(|owner| hidden.hides_group(&owner));
    !project_hidden
        && collection_id.is_none_or(|collection_id| {
            !hidden.hides_collection(&format!("{section_key}:{collection_id}"))
        })
}

/// The groups Collapse All and Expand Previous act on, out of `group_ids`: the projects without
/// their session groups, which keep their own collapse inside their project.
///
/// CDXC:Projects 2026-10-24 WHY:
/// Counted with the projects, the session groups a collapsed project hides read as expanded. With every project collapsed by hand, the More menu still offered Collapse All, which then collapsed only those hidden groups, and Expand Previous reopened only them, so the projects never opened and the button looked dead. A project group's own Collapse Projects leaves them out for the same reason.
pub fn toggle_all_project_ids<'a>(group_ids: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    group_ids
        .into_iter()
        .filter(|group_id| owner_project_group_id(group_id).is_none())
        .cloned()
        .collect()
}

/// The drawn projects Collapse All and Expand Previous act on: `toggle_all_project_ids` without
/// those that cannot fold, which would read as expanded for ever ([`GroupView::can_fold`]).
pub fn foldable_project_ids<'a>(groups: impl IntoIterator<Item = &'a GroupView>) -> Vec<String> {
    toggle_all_project_ids(
        groups
            .into_iter()
            .filter(|group| group.can_fold())
            .map(|group| &group.core.group_id),
    )
}

/// Marks the project whose session group holds the focused session, so a collapsed project, which
/// hides its session groups, still draws as active.
fn mark_projects_holding_active_session_group(groups: &mut [GroupView]) {
    let Some(owner) = groups
        .iter()
        .find(|group| group.core.is_active)
        .and_then(|group| owner_project_group_id(&group.core.group_id))
    else {
        return;
    };
    if let Some(project) = groups.iter_mut().find(|group| group.core.group_id == owner) {
        project.holds_active_session_group = true;
    }
}

/// Finds the projects whose only chat is a coordinator, and those of them with nothing else to show.
///
/// CDXC:Projects 2026-12-29 DECISION:
/// User: "when i click on project that has just 1 coordinataor we go and just show that coordiantor without expanding the project", "there's no indicator that this is what happened vs why sometimes we expand", "i think we just need to show crown and u hover says "Showing main coordinator"", "and we dont allow expanding it so chevron is dimmed basically". A click on a project opens its coordinator while that is the project's only chat (Q3451, 2026-12-28), the row shows the coordinator's crown, and it cannot be unfolded. This supersedes that day's "its arrow still folds the project". With other chats a click folds, as before. A coordinator with everything under it is one chat (own_rows.rs); a parked, snoozed or sleeping chat, a terminal, a browser tab and a chat in one of the project's session groups each count as another. Main Hub, No project, bots and GBots have no coordinator of their own and always fold.
///
/// CDXC:Projects 2026-12-31 DECISION:
/// User: "remove the crown from here not needed anymore" (when a project has just 1 coordinator). The project's row no longer shows the coordinator's crown, nor its "Showing main coordinator" hover text; the click and the dimmed chevron stay. This supersedes the crown of 2026-12-29.
///
/// CDXC:Projects 2026-12-29 WHY:
/// What only the unfolded project shows must stay reachable, so the chevron still works while the coordinator has threads under it (its chat lists only those that work or need the user), while the project has a session group, and while a tag filter or a hidden computer leaves some of its chats out.
/// SEE-ALSO: apps/desktop/src/app/native_sidebar/project_header.rs.
fn mark_only_coordinators(groups: &mut [GroupView], ui: &SidebarUiState) {
    let mut with_groups = BTreeSet::new();
    let mut with_group_chats = BTreeSet::new();
    for group in groups.iter() {
        if let Some(owner) = owner_project_group_id(&group.core.group_id) {
            if !group.core.sessions.is_empty() {
                with_group_chats.insert(owner.clone());
            }
            with_groups.insert(owner);
        }
    }
    for group in groups {
        let core = &group.core;
        let is_project = core.lane.is_none()
            && core.project_context.as_ref().is_some_and(|project| {
                !project.is_home
                    && !project.is_no_project
                    && project.gbot.is_none()
                    && project.bot_profile.is_none()
            });
        if !is_project || with_group_chats.contains(&core.group_id) {
            continue;
        }
        let mut own = core
            .sessions
            .iter()
            .filter(|session| session.nesting.is_own_row());
        let (Some(only), None) = (own.next(), own.next()) else {
            continue;
        };
        if !only.row.is_coordinator {
            continue;
        }
        group.only_coordinator = Some(only.row.sidebar_session_id.clone());
        group.nothing_to_unfold = core.sessions.len() == 1
            && !with_groups.contains(&core.group_id)
            && ui.selected_tag_filters.is_empty()
            && !core.machine_names.iter().any(|machine| machine.hidden);
    }
}

/// The groups a collection holds, `group_ids` being its ids: its projects and their session
/// groups, including those a collapsed project hides and leaves out of the ids, so the
/// collection's header counts their sessions and its menu and Select All act on them too.
pub fn collection_groups<'a>(
    groups: &'a [GroupView],
    group_ids: &'a [String],
) -> impl Iterator<Item = &'a GroupView> + 'a {
    groups.iter().filter(|group| {
        group_ids.contains(&group.core.group_id)
            || owner_project_group_id(&group.core.group_id)
                .is_some_and(|owner| group_ids.contains(&owner))
    })
}

/// The GBots space's list: the drawn bot groups, pinned first, then the bots of no department and
/// each department, each by its latest message (gbots.rs). Empty without a drawn bot.
fn gbots_section(
    rendered_ids: &[String],
    gbot_groups: &[&str],
    gbot_looks: &BTreeMap<&str, &ghostex_gx_protocol::presentation::PresentationGbotsBot>,
    groups: &[GroupView],
    ui: &SidebarUiState,
) -> Vec<super::gbots::GbotsSectionView> {
    let group_ids: Vec<String> = gbot_groups
        .iter()
        .filter(|group_id| rendered_ids.iter().any(|rendered| rendered == *group_id))
        .map(|group_id| (*group_id).to_string())
        .collect();
    if group_ids.is_empty() {
        return Vec::new();
    }
    let latest = |group_id: &str| {
        groups
            .iter()
            .find(|group| group.core.group_id == group_id)
            .map(super::gbots::latest_ms)
            .unwrap_or_default()
    };
    let newest_first = |ids: &mut Vec<String>| {
        ids.sort_by_cached_key(|group_id| std::cmp::Reverse(latest(group_id)));
    };
    const SPACE: &str = "space";
    let mut pinned_group_ids = Vec::new();
    let mut loose_group_ids = Vec::new();
    let mut departments: Vec<super::gbots::GbotsDepartmentView> = Vec::new();
    // The groups come in department order (gbots.rs `order_gbot_projects`): the loose bots, then
    // each department's bots together.
    for group_id in &group_ids {
        let look = gbot_looks.get(group_id.as_str());
        if look.is_some_and(|bot| bot.pinned) {
            pinned_group_ids.push(group_id.clone());
            continue;
        }
        let Some((department_id, bot)) = look.and_then(|bot| {
            bot.department_id
                .as_ref()
                .filter(|id| !id.is_empty())
                .map(|id| (id.clone(), *bot))
        }) else {
            loose_group_ids.push(group_id.clone());
            continue;
        };
        if let Some(department) = departments
            .iter_mut()
            .find(|department| department.department_id == department_id)
        {
            department.group_ids.push(group_id.clone());
            continue;
        }
        let storage_id = super::gbots::gbots_department_storage_id(SPACE, &department_id);
        departments.push(super::gbots::GbotsDepartmentView {
            name: bot
                .department_name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| "Department".to_string()),
            icon: bot.department_icon.clone().filter(|icon| !icon.is_empty()),
            collapsed: ui.collapse.collapsed_groups.contains(&storage_id),
            storage_id,
            department_id,
            group_ids: vec![group_id.clone()],
        });
    }
    newest_first(&mut pinned_group_ids);
    newest_first(&mut loose_group_ids);
    for department in &mut departments {
        let lead = department.group_ids.first().cloned().filter(|first| {
            gbot_looks
                .get(first.as_str())
                .is_some_and(|bot| bot.is_lead)
        });
        department.group_ids.retain(|id| Some(id) != lead.as_ref());
        newest_first(&mut department.group_ids);
        if let Some(lead) = lead {
            department.group_ids.insert(0, lead);
        }
    }
    vec![super::gbots::GbotsSectionView {
        home_group_id: String::new(),
        storage_id: super::gbots::gbots_section_storage_id(SPACE),
        collapsed: false,
        group_ids,
        pinned_group_ids,
        loose_group_ids,
        departments,
    }]
}

/// Whether `group_id` is a session group whose project is collapsed.
pub(crate) fn owner_project_collapsed(group_id: &str, ui: &SidebarUiState) -> bool {
    owner_project_group_id(group_id)
        .is_some_and(|owner| ui.collapse.collapsed_groups.contains(&owner))
}

/// The same, also for the projects this list draws `folded` whatever the user left them at.
fn owner_folded(group_id: &str, ui: &SidebarUiState, folded: &BTreeSet<String>) -> bool {
    owner_project_collapsed(group_id, ui)
        || owner_project_group_id(group_id).is_some_and(|owner| folded.contains(&owner))
}

/// A collapsed project counts the working, attention, question and awake rows of the session
/// groups it hides, so its header's status still shows an agent working in one of them.
fn fold_hidden_group_summaries(
    groups: &mut [GroupView],
    ui: &SidebarUiState,
    folded: &BTreeSet<String>,
) {
    let mut hidden: BTreeMap<String, GroupSummary> = BTreeMap::new();
    for group in groups.iter() {
        if !owner_folded(&group.core.group_id, ui, folded) {
            continue;
        }
        let Some(owner) = owner_project_group_id(&group.core.group_id) else {
            continue;
        };
        let total = hidden.entry(owner).or_default();
        let summary = &group.core.summary;
        total.working_count += summary.working_count;
        total.attention_count += summary.attention_count;
        total.background_work_count += summary.background_work_count;
        total.question_count += summary.question_count;
        total.approval_count += summary.approval_count;
        total.awake_count += summary.awake_count;
        total.running_count += summary.running_count;
    }
    if hidden
        .values()
        .all(|total| *total == GroupSummary::default())
    {
        return;
    }
    for group in groups.iter_mut() {
        let Some(total) = hidden.get(&group.core.group_id) else {
            continue;
        };
        if *total == GroupSummary::default() {
            continue;
        }
        let mut core = (*group.core).clone();
        core.summary.working_count += total.working_count;
        core.summary.attention_count += total.attention_count;
        core.summary.background_work_count += total.background_work_count;
        core.summary.question_count += total.question_count;
        core.summary.approval_count += total.approval_count;
        core.summary.awake_count += total.awake_count;
        core.summary.running_count += total.running_count;
        group.core = std::sync::Arc::new(core);
    }
}

/// Sets `inactive` on every project group: nothing in it or in its session groups runs, works or
/// waits on the user (the "Dim inactive projects" setting dims those headers).
fn mark_inactive_projects(groups: &mut [GroupView]) {
    let mut busy: BTreeSet<String> = BTreeSet::new();
    for group in groups.iter() {
        if !group.core.summary.is_quiet() {
            busy.insert(
                owner_project_group_id(&group.core.group_id)
                    .unwrap_or_else(|| group.core.group_id.clone()),
            );
        }
    }
    for group in groups.iter_mut() {
        if owner_project_group_id(&group.core.group_id).is_some() {
            continue;
        }
        let inactive = !busy.contains(&group.core.group_id);
        if group.core.summary.inactive != inactive {
            let mut core = (*group.core).clone();
            core.summary.inactive = inactive;
            group.core = std::sync::Arc::new(core);
        }
    }
}

/// The store's key for a machine tab id.
fn machine_key(machine_id: &str) -> MachineId {
    if machine_id == LOCAL_MACHINE_ID {
        MachineId::Local
    } else {
        MachineId::Remote(machine_id.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::toggle_all_project_ids;
    use crate::keys::{encode_workspace_subgroup_id, ProjectKey};
    use crate::sidebar_ui::{SidebarUiIntent, SidebarUiStore, ToggleAllProjectsInput};

    /// Every project collapsed by hand while a session group inside one is still open: the toggle
    /// sees only projects, so its first press expands them instead of collapsing the hidden group.
    #[test]
    fn toggle_all_projects_leaves_out_the_session_groups_a_collapsed_project_hides() {
        let project = ProjectKey::local("p1");
        let project_id = project.to_sidebar_group_id();
        let other_id = ProjectKey::local("p2").to_sidebar_group_id();
        let session_group_id = encode_workspace_subgroup_id(&project, "g1");
        let drawn = vec![
            project_id.clone(),
            session_group_id.clone(),
            other_id.clone(),
        ];

        let group_ids = toggle_all_project_ids(&drawn);
        assert_eq!(group_ids, vec![project_id.clone(), other_id.clone()]);

        let mut store = SidebarUiStore::new();
        for group_id in [&project_id, &other_id] {
            store.apply(SidebarUiIntent::ToggleGroupCollapsed {
                group_id: group_id.clone(),
            });
        }
        store.apply(SidebarUiIntent::ToggleAllProjects(ToggleAllProjectsInput {
            machine_id: "local".to_string(),
            group_ids,
        }));
        let collapsed = &store.state().collapse.collapsed_groups;
        assert!(!collapsed.contains(&project_id));
        assert!(!collapsed.contains(&other_id));
        assert!(!collapsed.contains(&session_group_id));
    }
}
