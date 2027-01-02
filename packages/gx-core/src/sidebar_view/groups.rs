//! One drawn group: its rows in display order, its sections, its counts, and its header tooltip
//! (project_tooltip.rs).
//!
//! Ported from the deleted sidebar page's `project-sections.ts` and `createSidebarGroups` (the focus
//! and browser-row overrides) in the deleted `gxserver-runtime/sidebar-groups.ts`.
//!
//! SEE-ALSO: packages/core-ui/group-session-summary.ts (deleted 2026-10-01).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::keys::SessionKey;

use super::inputs::{SectionId, SidebarSettings, SidebarUiState};
use super::lanes::LanePlan;
use super::ordering::{held_out_of_working, order_rows_for_display, row_deadline_ms};
use super::sections::{project_session_sections, SectionLayout};
use super::tags::matches_session_filters;
use super::threads::{nest_threads, thread_drawn_apart};
use super::view::{
    FoldedWorktree, GroupActionTarget, GroupCore, GroupSummary, GroupView, NeedsYou,
    ProjectContextView, RemoteMachineView, SessionRow, SessionView, ThreadTally, WorktreeView,
};
use super::worker_order::WorkerOrder;

/// Where a group's rows come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupKind {
    Project,
    /// A user-made session group inside a project.
    Subgroup,
    /// A chat on a line of its own (`lanes.rs`).
    Lane,
}

/// The project facts a project group draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectContextInput {
    pub(crate) project_id: String,
    pub(crate) title: String,
    pub(crate) path: String,
    pub(crate) icon_data_url: Option<Arc<str>>,
    pub(crate) icon_tile: Option<ghostex_gx_protocol::ProjectIconTile>,
    pub(crate) ghost_color: Option<String>,
    pub(crate) discovered_icon_data_url: Option<Arc<str>>,
    pub(crate) worktree: Option<WorktreeView>,
    /// The names of the repos the folder covers when it covers several.
    pub(crate) repos: Vec<String>,
    /// The project's extra folders beside its main folder `path` (server/src/domain/project_folders.rs).
    pub(crate) extra_folders: Vec<String>,
    /// The extra folders its gxserver found gone.
    pub(crate) missing_extra_folders: Vec<String>,
    pub(crate) diff_stats: super::inputs::ProjectDiffStats,
    /// How many worktree projects name this project as their parent.
    pub(crate) worktree_count: usize,
    pub(crate) git_remote_origin_url: Option<String>,
    pub(crate) git_provider: Option<ghostex_gx_protocol::git_provider::GitHostProvider>,
    /// The repository's root folder (`git rev-parse --show-toplevel`) as the machine's gxserver
    /// reports it, so a subfolder of a repository is told apart from the repository itself.
    pub(crate) git_repository_root_path: Option<String>,
    pub(crate) git_work_tree: bool,
    pub(crate) bot_profile: Option<String>,
    pub(crate) bot_gateway_running: bool,
    pub(crate) bot_runs_today: u64,
    pub(crate) work_mode: bool,
    pub(crate) autopilot: Option<bool>,
    pub(crate) muted: bool,
    pub(crate) muted_by_space: bool,
    pub(crate) work_linear: bool,
    pub(crate) work_linear_create: bool,
    pub(crate) work_pull_requests: bool,
    pub(crate) work_github: bool,
    pub(crate) work_tracker_github: bool,
    pub(crate) work_jira_create_url: Option<String>,
    /// The home project (`PresentationProject::is_home`), drawn under Main Hub's row.
    pub(crate) is_home: bool,
    /// Ask Ghostex AI's project (`PresentationProject::is_help_home`): its chats are listed in
    /// Main Hub (`chief.rs` `lift_into_home`) and its own group is never drawn empty.
    pub(crate) is_help_home: bool,
    /// The No project project (`PresentationProject::is_no_project`): drawn only while it
    /// holds a session (`is_empty_no_project` in assemble.rs), and its menu offers only New Chat and Hide (Q5282 A).
    pub(crate) is_no_project: bool,
    /// Only an agent's worker made its folder a project (`PresentationProject::added_by_agent`):
    /// drawn only while it holds a session (`is_empty_worker_folder` in assemble.rs).
    pub(crate) added_by_agent: bool,
    /// Autopilot's supervisor system project (`PresentationProject::autopilot_supervisor_project`):
    /// its sessions are listed under Autopilot in Ghostex AI while Main Hub is on, and its own
    /// project group is never drawn.
    pub(crate) is_autopilot: bool,
    /// The GBot this project is the folder of (`PresentationProject::gbots_bot`), drawn as the
    /// bot's row in Main Hub's GBots section (gbots.rs).
    pub(crate) gbot: Option<ghostex_gx_protocol::presentation::PresentationGbotsBot>,
    /// The project's folder is missing: the header's mark and its popover (folder_problem.rs).
    pub(crate) folder_problem: Option<super::folder_problem::FolderProblemView>,
}

/// Who is focused right now, in the vocabulary the rows compare against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FocusKey {
    pub(crate) active_group_id: Option<String>,
    pub(crate) active_project_id: Option<String>,
    /// The raw session id, as the old runtime's focus payload carries it.
    pub(crate) focused_session_id: Option<String>,
    pub(crate) visible_session_ids: Vec<String>,
}

/// One row of a group, with the number the cache minted for it. A row keeps its number while it
/// is reused, so a group can tell whether its rows moved by comparing numbers rather than the
/// addresses behind them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowRef {
    pub(crate) id: u64,
    pub(crate) row: Arc<SessionRow>,
}

/// One group before its rows are ordered and filtered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupPlan {
    pub(crate) group_id: String,
    pub(crate) storage_id: String,
    pub(crate) title: String,
    pub(crate) kind: GroupKind,
    /// The project's own rows in the daemon's order, then the group's members.
    pub(crate) rows: Vec<RowRef>,
    pub(crate) project: Option<Arc<ProjectContextInput>>,
    /// The remote machine this group belongs to, with the raw project id in that machine's daemon.
    pub(crate) remote_machine: Option<RemoteMachineView>,
    /// [`GroupCore::is_stale`](super::view::GroupCore::is_stale).
    pub(crate) is_stale: bool,
    /// [`GroupCore::machine_names`]: set by the one-list merge (`merged.rs`).
    pub(crate) machine_names: Vec<super::view::MachineChip>,
    /// [`GroupCore::action_target`]: set by the one-list merge (`merged.rs`).
    pub(crate) action_target: Option<PlanActionTarget>,
    /// [`GroupCore::folded_worktrees`]: set by `worktree_fold.rs` (and carried by the merge).
    pub(crate) folded_worktrees: Vec<FoldedWorktreePlan>,
    /// What a chat's own line needs (`lanes.rs`), and whether that is open.
    pub(crate) lane: Option<(LanePlan, bool)>,
}

impl GroupPlan {
    /// Whether only agents' workers made this entry's folders projects, a folded worktree's included.
    pub(crate) fn is_worker_folder(&self) -> bool {
        self.project
            .as_ref()
            .is_some_and(|project| project.added_by_agent)
            && self
                .folded_worktrees
                .iter()
                .all(|worktree| worktree.project.added_by_agent)
    }
}

/// A worktree project whose rows a parent project's plan took (`worktree_fold.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoldedWorktreePlan {
    pub(crate) group_id: String,
    pub(crate) project: Arc<ProjectContextInput>,
    pub(crate) remote_machine: Option<RemoteMachineView>,
}

/// The project a merged group's creating actions go to, before it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlanActionTarget {
    pub(crate) group_id: String,
    pub(crate) project: Arc<ProjectContextInput>,
    pub(crate) remote_machine: Option<RemoteMachineView>,
}

/// A built group: what is drawn, plus what the top level needs from every group, drawn or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupBuild {
    pub(crate) core: Arc<GroupCore>,
    /// Every row of the group, before the tag filter; the machine and Space counts read these.
    pub(crate) store_rows: Vec<SessionView>,
    /// The tag filter is on and left the group empty, so it is not drawn.
    pub(crate) tag_filtered_out: bool,
    /// The next moment a row moves section or place on its own.
    pub(crate) deadline_ms: Option<u64>,
    /// The order its unfolded coordinators' workers are drawn in; none while the group is folded.
    pub(crate) worker_order: WorkerOrder,
}

impl GroupBuild {
    pub(crate) fn contains_focused_session(&self) -> bool {
        self.store_rows.iter().any(|session| session.is_focused)
    }
}

/// Gives a group that ended up as it was the record it had. `assemble` writes into copies of the
/// built records (a quiet project is marked inactive in each new list), and a host keeps a group's
/// menu for as long as the group's record is the same one.
pub(crate) fn keep_same_groups(before: &[GroupView], groups: &mut [GroupView]) {
    let before: HashMap<&str, &Arc<GroupCore>> = before
        .iter()
        .map(|group| (group.core.group_id.as_str(), &group.core))
        .collect();
    for group in groups {
        let known = before.get(group.core.group_id.as_str());
        if let Some(known) = known.filter(|known| **known == &group.core) {
            group.core = Arc::clone(known);
        }
    }
}

/// Builds one group.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_group(
    plan: &GroupPlan,
    focus: &FocusKey,
    ui: &SidebarUiState,
    settings: &SidebarSettings,
    thread_tallies: &HashMap<SessionKey, ThreadTally>,
    coordinator_titles: &HashMap<SessionKey, String>,
    home_folder: Option<&str>,
    now_ms: u64,
    reusable_folded_worktrees: Option<Arc<Vec<FoldedWorktree>>>,
    skip_folded_worktrees: bool,
    waits_in_groups: usize,
) -> GroupBuild {
    let rows: Vec<Arc<SessionRow>> = plan.rows.iter().map(|row| row.row.clone()).collect();
    let is_active = focus.active_group_id.as_deref() == Some(plan.group_id.as_str());
    let project_is_active = plan.project.as_ref().is_some_and(|project| {
        focus.active_project_id.as_deref() == Some(project.project_id.as_str())
    });
    // A focused browser tab takes the focus mark away from every session row of the group.
    let browser_owns_focus = is_active
        && rows
            .iter()
            .any(|row| row.is_browser && project_is_active && row.browser_is_active);
    let store_rows: Vec<SessionView> = rows
        .iter()
        .map(|row| {
            let (is_focused, is_visible) = if row.is_browser {
                (
                    is_active && project_is_active && row.browser_is_active,
                    is_active && project_is_active && row.browser_is_visible,
                )
            } else {
                let raw = row.key.as_ref().map(|key| key.session_id.as_str());
                (
                    is_active
                        && !browser_owns_focus
                        && raw.is_some()
                        && raw == focus.focused_session_id.as_deref(),
                    is_active
                        && raw.is_some_and(|raw| {
                            focus
                                .visible_session_ids
                                .iter()
                                .any(|visible| visible == raw)
                        }),
                )
            };
            SessionView {
                is_focused,
                is_visible,
                nesting: Default::default(),
                machine_fold: None,
                thread_of: None,
                crew_working: row.counts_its_crew()
                    && row
                        .key
                        .as_ref()
                        .and_then(|key| thread_tallies.get(key))
                        .is_some_and(|tally| tally.crew_working),
                is_multi_selected: ui
                    .selected_session_ids
                    .iter()
                    .any(|selected| *selected == row.sidebar_session_id),
                row: row.clone(),
            }
        })
        .collect();

    let is_home = plan.project.as_ref().is_some_and(|project| project.is_home);
    let lane = plan.lane.as_ref().map(|(lane, _)| lane);
    let GroupLayout {
        mut sessions,
        mut lead,
        layout,
        tag_filtered_out,
        worker_order,
        ..
    } = lay_out_group_rows(
        &store_rows,
        &plan.storage_id,
        is_active,
        is_home,
        lane,
        ui,
        settings,
        now_ms,
    );
    for session in sessions.iter_mut().chain(&mut lead) {
        if let Some(tally) = session
            .row
            .key
            .as_ref()
            .filter(|_| session.row.folds_threads() || session.row.is_chief)
            .and_then(|key| thread_tallies.get(key))
        {
            session.nesting.threads = *tally;
            // Ghostex AI's workers stand in other groups and hide their own dots, so its row says
            // what they need, as `nest_threads` does for a coordinator with its threads under it.
            if session.row.is_chief {
                let mut dots = session
                    .row
                    .crew_working_dot(tally.crew_working, tally.needs_you)
                    .unwrap_or_default();
                dots.approval |= tally.needs_you && tally.approval == 0;
                session.nesting.team_status = dots;
            }
        }
        session.thread_of = thread_drawn_apart(&session.row, &session.nesting, coordinator_titles);
    }
    let summary = group_summary(&sessions);
    let collapsed = match &plan.lane {
        Some((_, open)) => !open,
        // Ghostex AI is one row, with nothing to fold.
        None => !is_home && ui.collapse.collapsed_groups.contains(&plan.group_id),
    };
    let core =
        GroupCore {
            group_id: plan.group_id.clone(),
            storage_id: plan.storage_id.clone(),
            title: plan.title.clone(),
            title_tooltip: plan.project.as_ref().map(|project| {
                super::project_tooltip::project_title_tooltip(
                    plan,
                    project,
                    super::own_rows::own_row_count(&sessions),
                    summary.muted_waiting + waits_in_groups,
                    home_folder,
                )
            }),
            is_active,
            project_context: plan.project.as_deref().map(|project| {
                let mut project = project_context_view(project);
                // One computer's copy of a merged project is muted and another's isn't (it was away
                // then): its chats still tell the user, so the header offers Mute.
                let machine = (plan.remote_machine.as_ref())
                    .map_or(super::LOCAL_MACHINE_ID, |machine| &machine.machine_id);
                let tells = |row: &RowRef| {
                    !row.row.muted
                        && row.row.coordinator_parent.is_none()
                        && (row.row.key.as_ref()).is_some_and(|key| {
                            key.machine.remote_id().unwrap_or(super::LOCAL_MACHINE_ID) != machine
                        })
                };
                if plan.machine_names.len() > 1 && plan.rows.iter().any(tells) {
                    project.muted = false;
                    project.muted_by_space = false;
                }
                project
            }),
            summary,
            collapsed,
            lane: plan
                .lane
                .as_ref()
                .map(|(lane, open)| lane.view(lead, *open, &store_rows, is_active, now_ms)),
            all: super::lanes::status_of(store_rows.iter().filter(|row| {
                !(row.row.is_parked || super::ordering::is_snoozed(&row.row, now_ms))
            })),
            hover_actions_expanded: ui
                .collapse
                .expanded_hover_actions
                .contains(&plan.storage_id),
            folders_expanded: ui
                .collapse
                .expanded_project_folders
                .contains(&plan.storage_id),
            sections: layout.sections,
            sessions,
            remote_machine: plan.remote_machine.clone(),
            is_stale: plan.is_stale,
            machine_names: plan.machine_names.clone(),
            action_target: plan.action_target.as_ref().map(|target| GroupActionTarget {
                group_id: target.group_id.clone(),
                project_context: project_context_view(&target.project),
                remote_machine: target.remote_machine.clone(),
            }),
            folded_worktrees: if skip_folded_worktrees {
                Arc::default()
            } else if let Some(reused) = reusable_folded_worktrees {
                reused
            } else {
                Arc::new(
                    plan.folded_worktrees
                        .iter()
                        .map(|folded| FoldedWorktree {
                            group_id: folded.group_id.clone(),
                            project_context: project_context_view(&folded.project),
                            remote_machine: folded.remote_machine.clone(),
                        })
                        .collect(),
                )
            },
        };
    GroupBuild {
        deadline_ms: rows
            .iter()
            .filter_map(|row| row_deadline_ms(row, now_ms))
            .min(),
        worker_order: if collapsed {
            WorkerOrder::default()
        } else {
            worker_order
        },
        core: Arc::new(core),
        store_rows,
        tag_filtered_out,
    }
}

/// What a project header draws of its project.
fn project_context_view(project: &ProjectContextInput) -> ProjectContextView {
    ProjectContextView {
        project_id: project.project_id.clone(),
        path: project.path.clone(),
        icon_data_url: project.icon_data_url.clone(),
        icon_tile: project.icon_tile.clone(),
        ghost_color: project.ghost_color.clone(),
        discovered_icon_data_url: project.discovered_icon_data_url.clone(),
        diff_stats: project.diff_stats,
        worktree: project.worktree.clone(),
        repos: project.repos.clone(),
        extra_folders: project.extra_folders.clone(),
        missing_extra_folders: project.missing_extra_folders.clone(),
        git_remote_origin_url: project.git_remote_origin_url.clone(),
        git_repository_root_path: project.git_repository_root_path.clone(),
        git_provider: project.git_provider,
        git_work_tree: project.git_work_tree,
        bot_profile: project.bot_profile.clone(),
        bot_gateway_running: project.bot_gateway_running,
        work_mode: project.work_mode,
        autopilot: project.autopilot,
        muted: project.muted,
        muted_by_space: project.muted_by_space,
        work_linear: project.work_linear,
        work_linear_create: project.work_linear_create,
        work_pull_requests: project.work_pull_requests,
        work_github: project.work_github,
        work_tracker_github: project.work_tracker_github,
        work_jira_create_url: project.work_jira_create_url.clone(),
        is_home: project.is_home,
        is_no_project: project.is_no_project,
        gbot: project.gbot.clone(),
        folder_problem: project.folder_problem.clone(),
    }
}

/// What [`lay_out_group_rows`] returns.
pub(crate) struct GroupLayout {
    /// The rows in display order, after the tag filter, threads under their coordinators.
    pub(crate) sessions: Vec<SessionView>,
    /// The section each of those rows sits under.
    pub(crate) section_by_session: Vec<SectionId>,
    pub(crate) layout: SectionLayout,
    /// The chat a lane's header stands for, which is not among the rows (`lanes.rs`).
    pub(crate) lead: Option<SessionView>,
    /// The tag filter is on and left the group empty.
    pub(crate) tag_filtered_out: bool,
    pub(crate) worker_order: WorkerOrder,
}

/// A group's rows (in the group's own order) as the list draws them: sorted into display order, tag
/// filtered, threads nested under their coordinators, and split into sections. Also says whether the tag filter left the group empty.
///
/// CDXC:Sidebar 2026-10-01 WHY:
/// The list and a drag's drop line both call this, so the line is drawn where the row really lands
/// (`SidebarViewModel::preview_session_drop`). A line computed from the hovered row alone was wrong
/// wherever the layout rules move a row on their own: Last Activity order, new sessions leading,
/// threads following their coordinator, drafts and parked rows.
pub(crate) fn lay_out_group_rows(
    store_rows: &[SessionView],
    storage_id: &str,
    is_active: bool,
    is_home: bool,
    lane: Option<&LanePlan>,
    ui: &SidebarUiState,
    settings: &SidebarSettings,
    now_ms: u64,
) -> GroupLayout {
    let rows: Vec<Arc<SessionRow>> = store_rows
        .iter()
        .map(|session| session.row.clone())
        .collect();
    let held = if settings.group_working_sessions {
        held_out_of_working(store_rows)
    } else {
        Default::default()
    };
    let ordered = order_rows_for_display(
        &rows,
        settings.sort_mode,
        settings.project_session_order,
        settings.pinned_session_order,
        settings.enable_session_parking,
        settings.group_working_sessions,
        &held,
        crate::keys::parse_workspace_subgroup_id(storage_id).is_none(),
        now_ms,
    );
    let sessions: Vec<SessionView> = ordered
        .into_iter()
        .map(|index| store_rows[index].clone())
        .filter(|session| {
            matches_session_filters(
                session.row.effective_tag.as_deref(),
                session.row.cloud_box.is_some(),
                &ui.selected_tag_filters,
            )
        })
        .collect();
    let tag_filtered_out = !ui.selected_tag_filters.is_empty() && sessions.is_empty();
    let lane_lead = lane.and_then(|lane| lane.lead.as_deref());
    // A coordinator (or a lead) is folded unless the user unfolded it during this run. A lane's
    // own has a heading over its threads for that.
    let folded_coordinators: BTreeSet<String> = sessions
        .iter()
        .filter(|session| session.row.folds_threads())
        .map(|session| session.row.sidebar_session_id.clone())
        .filter(|id| lane_lead != Some(id.as_str()))
        .filter(|id| !ui.collapse.expanded_coordinators.contains(id))
        .collect();
    // A lane's coordinator folded by the heading over its threads, which stands only while the lane
    // has chats of its own.
    let resting = lane_lead.filter(|lead| {
        !ui.collapse.expanded_coordinators.contains(*lead)
            && sessions.iter().any(|session| {
                session.row.coordinator_parent.is_none() && session.row.sidebar_session_id != **lead
            })
    });
    let (mut sessions, mut section_by_session, worker_order) = nest_threads(
        sessions,
        settings.enable_session_parking,
        settings.group_working_sessions,
        &held,
        &folded_coordinators,
        &ui.collapse.expanded_coordinator_older_threads,
        &ui.opened_last,
        &ui.worker_order,
        resting,
        now_ms,
    );
    super::chief::order_home_machine_rows(&mut sessions, &mut section_by_session, is_home);
    let mut section_collapse = ui
        .collapse
        .section_collapse
        .get(storage_id)
        .copied()
        .unwrap_or_default();
    // Autopilot's rows reach the home group only in Autopilot's own list, which draws no heading
    // to unfold them by (CDXC:Autopilot 2026-12-05 in chief.rs `split_autopilot_rows`).
    if is_home {
        section_collapse.autopilot = false;
    }
    let lead = lane.and_then(|lane| lane.place_rows(&mut sessions, &mut section_by_session));
    if let Some(lead) = lane_lead {
        // Alone in the lane they have no heading, and the lane's own fold is their coordinator's.
        let alone = section_by_session
            .iter()
            .all(|section| *section == SectionId::Threads);
        section_collapse.threads = !alone && !ui.collapse.expanded_coordinators.contains(lead);
    }
    let lead = lead.map(|mut lead| {
        lead.nesting.collapsed = section_collapse.threads;
        lead
    });
    let older_threads = lead
        .as_ref()
        .is_some_and(|lead| lead.nesting.older_threads > 0);
    let layout = project_session_sections(
        &sessions,
        &section_by_session,
        is_active,
        section_collapse,
        older_threads,
    );
    GroupLayout {
        sessions,
        lead,
        section_by_session,
        layout,
        tag_filtered_out,
        worker_order,
    }
}

/// `getGroupSessionSummary` plus `getAwakeTerminalAndBrowserCount`.
pub(crate) fn group_summary(sessions: &[SessionView]) -> GroupSummary {
    let mut summary = GroupSummary::default();
    for session in sessions {
        let row = &session.row;
        // A worker adds only its red dot (CDXC:Coordinators 2026-12-07 in view.rs `is_worker`); its
        // coordinator counts as working for it (`SessionView::crew_working`).
        if session.counted_working() {
            summary.working_count += 1;
        }
        if row.waits_muted() {
            summary.muted_waiting += 1;
        }
        match row.counted_needs_you() {
            Some(NeedsYou::Approval) => summary.approval_count += 1,
            Some(NeedsYou::Question) => summary.question_count += 1,
            Some(NeedsYou::Attention) => summary.attention_count += 1,
            None => {}
        }
        if session.counted_background_work() {
            summary.background_work_count += 1;
        }
        let is_terminal_or_browser = row.is_browser
            || row.session_kind.as_deref() == Some("terminal")
            || row.session_kind.as_deref() == Some("browser");
        if row.lifecycle_state == "running" {
            summary.running_count += 1;
        }
        if row.lifecycle_state == "running"
            && is_terminal_or_browser
            && session.nesting.is_own_row()
        {
            summary.awake_count += 1;
        }
    }
    summary
}

#[cfg(test)]
mod summary_tests {
    use std::sync::Arc;

    use super::group_summary;
    use crate::sidebar_view::view::{RowNesting, SessionRow, SessionView};

    fn view(row: SessionRow) -> SessionView {
        SessionView {
            row: Arc::new(row),
            is_focused: false,
            is_visible: false,
            is_multi_selected: false,
            nesting: RowNesting::default(),
            machine_fold: None,
            thread_of: None,
            crew_working: false,
        }
    }

    /// A header counts a row waiting for approval in its own red count only, even when it also has
    /// a question or sits in attention; the pink and blue counts keep the rest.
    #[test]
    fn approval_rows_count_red_only() {
        let summary = group_summary(&[
            view(SessionRow {
                activity: "attention".to_string(),
                pending_question_count: 1,
                awaiting_approval: true,
                ..SessionRow::default()
            }),
            view(SessionRow {
                activity: "attention".to_string(),
                pending_question_count: 1,
                ..SessionRow::default()
            }),
            view(SessionRow {
                activity: "attention".to_string(),
                ..SessionRow::default()
            }),
        ]);
        assert_eq!(
            (
                summary.approval_count,
                summary.question_count,
                summary.attention_count
            ),
            (1, 1, 1)
        );
    }
}
