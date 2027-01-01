//! The sidebar list as data: the groups, sections, rows, collections, Spaces, and empty state the
//! native renderer draws.
//!
//! The pipeline mirrors the TypeScript one it replaces, in the same order: project facts
//! (`projects`), which sessions belong to which group (`membership`), one row per session
//! (`rows`, `session_text`), the order and sections of a group (`ordering`, `sections`,
//! `groups`), and the list around them (`spaces`, `collections`, `assemble`). `model` holds the
//! cache that keeps all of it up to date from a `ChangeSummary`, and `inputs` and `view` are the
//! two ends a host talks to.

pub(crate) mod active_projects;
pub(crate) mod agents;
mod armed_actions;
mod assemble;
mod chief;
mod close_after_done;
pub(crate) mod close_successor;
pub(crate) mod collections;
mod computers;
mod daemon_wait;
mod draft_arrivals;
mod drop_landing;
pub mod extension_panel;
pub(crate) mod folder_problem;
pub(crate) mod gbots;
mod groups;
#[cfg(test)]
mod hide_empty_tests;
pub(crate) mod home_space;
mod inputs;
mod lanes;
mod links;
mod machine_connection;
pub(crate) mod machine_spaces;
mod machine_switch;
mod machine_tab_layout;
mod machines;
pub(crate) mod membership;
pub(crate) mod merged;
pub(crate) mod merged_order;
mod model;
pub(crate) mod narrow_column;
#[cfg(test)]
mod opened_by_tests;
pub(crate) mod ordering;
mod own_rows;
mod placed_chats;
mod program_status;
mod project_drop_landing;
mod project_tooltip;
pub(crate) mod projects;
mod reveal;
pub(crate) mod rows;
pub(crate) mod same_project;
mod sections;
#[cfg(test)]
mod session_notes_tests;
pub(crate) mod session_slot;
mod session_text;
pub(crate) mod slot_hotkey;
mod space_groups;
mod space_landing;
mod space_project_icon;
#[cfg(test)]
mod space_project_icon_tests;
mod space_sleep;
mod space_start;
mod space_switch;
pub(crate) mod spaces;
pub(crate) mod status_tags;
pub(crate) mod tags;
pub(crate) mod text;
mod thread_fold;
mod threads;
#[cfg(test)]
pub(crate) use threads::MAX_DEPTH as MAX_THREAD_DEPTH;
pub(crate) use threads::{
    is_finished_thread, is_recent_thread, lay_out_tree, offer_in_banner, recent_thread_deadline_ms,
    KeptTally, TreeChildren, TreeSpot, TreeStep,
};
pub(crate) mod view;
mod work;
mod worker_order;
pub(crate) mod workspaces;
mod worktree_fold;
pub(crate) use worker_order::{crew_order, WorkerFacts};
pub use worker_order::{CrewOrder, WorkerOrder};

pub use active_projects::{
    project_list_merges_machines, ACTIVE_RECENT_MS, ACTIVE_SPACE_ID, ACTIVE_SPACE_LABEL,
};
pub use armed_actions::{
    armed_actions_by_session, has_armed_actions, ArmedAction, ARMED_ACTION_CLOSE_AFTER_DONE,
    ARMED_ACTION_DELAYED_SEND,
};
pub use assemble::{
    collection_groups, foldable_project_ids, owner_project_group_id, toggle_all_project_ids,
};
pub use chief::{ChiefRowView, HomeHeaderView, CHIEF_TITLE};
pub use close_successor::{
    close_project_group_is_active, close_project_successor_candidates,
    close_project_successor_group_order, first_awake_successor_session_id, is_awake_successor_row,
};
pub use collections::{Collection, CollectionsState};
pub use computers::{most_urgent, ListedComputer};
pub use daemon_wait::{
    DAEMON_RETRY_INTERVAL_MS, SERVICE_START_FAILED_TITLE, SESSIONS_LOADING_DETAIL,
    SESSIONS_LOADING_TITLE,
};
pub use draft_arrivals::{
    open_draft_headings, project_draft_rows, project_session_rows, DraftArrival, DraftArrivals,
    DraftRow, DRAFT_ARRIVAL_WINDOW_MS, DRAFT_CLOCK_SLACK_MS, DRAFT_FOCUS_WAIT_MS,
};
pub use drop_landing::{DropLanding, DropWrites, TreeDropTarget};
pub use folder_problem::{FolderProblemCause, FolderProblemPath, FolderProblemView};
pub use gbots::{
    gbots_department_storage_id, gbots_section_storage_id, GbotsDepartmentView, GbotsSectionView,
};
pub use home_space::{HOME_SPACE_ID, HOME_SPACE_LABEL};
pub(crate) use inputs::Stay;
pub use inputs::{
    project_machine_key, CloseAfterDoneInput, DelayedSendInput, ExtensionDock, MachineTabInput,
    OpenedLast, PinnedSessionOrder, ProjectDiffStats, ProjectSessionOrder, SectionCollapse,
    SectionId, SessionSortMode, SidebarCollapseState, SidebarHiddenItems, SidebarHostInputs,
    SidebarInputs, SidebarMode, SidebarSettings, SidebarUiState, UnavailableState,
    UnifiedSessionOrder, GROUP_WORKING_SESSIONS_SETTING_KEY, LOCAL_MACHINE_ID,
    MACHINE_STATE_CONNECTED, MAX_RECENT_SPACE_IDS, MAX_RECENT_SPACE_SESSION_IDS,
    PINNED_SESSION_ORDER_SETTING_KEY, PROJECT_SESSION_ORDER_SETTING_KEY,
    UNIFIED_SESSION_ORDER_SETTING_KEY,
};
pub use lanes::LanePlan;
pub use links::{
    link_chips_that_fit, SessionLink, SessionLinkGlyph, SessionLinkKind, SessionLinkTone,
    SessionLinks, SessionLinksBadge, SessionLinksChatPill, SessionLinksDisplay, SessionLinksRow,
    SuggestedSessionLink, SUGGESTED_SHOWN_FIRST,
};
pub use machine_connection::{
    machine_state_copy, machine_state_is_busy, machine_state_is_failure, machine_state_short_word,
    THIS_COMPUTER_NOTICE_STATE,
};
pub use machine_switch::{
    machine_switch_memory, plan_machine_switch_restore, MACHINE_SESSION_MEMORY_SPACE_ID,
};
pub use machine_tab_layout::{
    machine_tab_layout, machine_tab_reveal_offset, machine_tabs_out_of_view, MachineTabLayout,
};
pub use machines::{finished_turn_waits_for_crew, ghostex_ai_activity, ghostex_ai_status};
pub use merged_order::{merged_projects_as_drawn, MergedProjectRow};
pub use model::{RetiredSidebarCache, SidebarUpdateWork, SidebarViewModel};
pub use narrow_column::{
    column_entries, column_last_chat_at_home, column_space_at_home, column_status_of_home,
    inputs_in_space, ColumnEntry,
};
pub use ordering::session_is_snoozed;
pub use own_rows::{own_row_count, own_rows_by_project, ListedSession};
pub use project_drop_landing::{ProjectDropLanding, ProjectDropRow};
pub use project_tooltip::{
    ProjectTooltip, ProjectTooltipPart, ProjectTooltipRow, ProjectTooltipTone,
};
pub use projects::{
    is_ghostex_own_project, project_sidebar_icon_data_url, project_sidebar_icon_tile,
};
pub use reveal::{
    reveal_plan, sidebar_mode_of_row, space_for_focused_row, FocusedRowSpace, SidebarRevealPlan,
};
pub use same_project::{copies_on_other_computers, same_project_keys};
pub use session_slot::{rendered_session_ids, session_slot_plan, SessionSlotPlan};
pub use slot_hotkey::{project_slot_plan, ProjectSlotPlan};
pub use space_groups::{SpaceGroups, SpacePlace};
pub use space_landing::space_landing_project_ids;
pub use space_sleep::{plan_space_sleep, SpaceSleepPlan, SpaceSleepPlans, SpaceSleepScope};
pub use space_start::{
    has_any_space, next_space_look, space_start_rows, space_suggestion_step, SpaceStartRow,
    SPACE_SUGGESTION_STEPS,
};
pub use space_switch::{
    plan_space_switch_restore, plan_workspace_switch_restore, SpaceSwitchFocus,
};
pub use spaces::{Space, SpacesState, OTHER_SPACE_ID};
pub use status_tags::{
    keep_status_entries, with_status_entries, without_status_entries, StatusGroup,
};
pub use tags::{
    tag_choice, tag_choices, TagChoice, TagListItem, TagListItemKind, TagPresentation,
    UNTAGGED_TAG_FILTER,
};
pub use view::{
    rename_shake_key, CollectionView, CoordinatorBadge, CoordinatorBadgeTone, DelayedSendView,
    EmptyState, FoldedStatus, FoldedWorktree, GroupActionTarget, GroupCore, GroupSummary,
    GroupView, LabelDeadline, LaneView, MachineChip, MachineFold, MachineNotice, MachineSummary,
    MachineTabView, NeedsYou, OrderItem, OrderKind, ProjectContextView, ProjectCopy,
    RemoteMachineView, RowNesting, RowWorktree, SectionView, SessionMenuFacts, SessionRow,
    SessionTiming, SessionView, ShowAllProjectsRow, SidebarView, SpaceFirstProject, SpaceSavedIcon,
    SpaceView, ThreadTally, TileStatus, WorktreeView, RENAME_SHAKE_FRESH_MS,
};
pub use work::{
    CleanupKept, CoordinatorMergedWorktree, CoordinatorMergedWorktrees, SessionWork,
    WorkGithubIssue, WorkLinearIssue, WorkLinearProject, WorkPullRequest,
};
pub use workspaces::{
    project_workspace_id, remote_window_workspace, window_machine_tabs, window_spaces,
    window_workspace, WindowWorkspace,
};
