//! What the Unified sidebar draws, as the store installs it.

use crate::app::native_sidebar::project_tile::ProjectMark;
use std::sync::Arc;

use ghostex_gx_core::SessionRow;
use ghostex_gx_core::unified_sidebar::{
    UnifiedBranchLine, UnifiedCrew, UnifiedFilter, UnifiedFilterOptions, UnifiedGroupHead,
    UnifiedShelf, UnifiedStatus,
};

use crate::app::native_sidebar::model::{NativeSidebarGroup, NativeSidebarSession};
use crate::app::native_sidebar::threads::OlderThreadsRow;

/// One session card.
#[derive(Clone, Debug)]
pub(crate) struct UnifiedCard {
    /// The classic row of the same session, whose menu, hover buttons and agent icon the card
    /// reuses.
    pub(crate) session: Arc<NativeSidebarSession>,
    pub(crate) row: Arc<SessionRow>,
    /// The repository's icon (gx-core unified_sidebar/repo_icon.rs picks whose).
    pub(crate) repo_icon: Option<ProjectMark>,
    pub(crate) repo_label: String,
    /// gx-core `RepoIdentity::key`: the group a pinned card is dragged within.
    pub(crate) repo_key: String,
    pub(crate) status: Option<UnifiedStatus>,
    /// What its third line says (gx-core `unified_branch_line`).
    pub(crate) branch_line: UnifiedBranchLine,
    /// It sits under its project's header, which names the project.
    pub(crate) in_group: bool,
    /// The open Space shows its first project's icon, so the project's name stands without one
    /// (gx-core `UnifiedSpaceScope::hides_project_icons_of`).
    pub(crate) hide_project_icon: bool,
    /// Set on a row with threads under it: its fold, crew count and folded dots (gx-core
    /// `UnifiedCrew`).
    pub(crate) crew: Option<UnifiedCrew>,
    /// On a card: the thread rows drawn under it now, in order (gx-core `drawn_lines`). Empty on a
    /// thread row, whose own threads are lines of its card.
    pub(crate) lines: Vec<UnifiedCardLine>,
    /// On a card: the status of every session under it, drawn or folded away, for a folded
    /// project header's dot.
    pub(crate) statuses_below: Vec<UnifiedStatus>,
}

/// One line under a card, drawn by the Project sidebar's own rows (unified/threads.rs).
#[derive(Clone, Debug)]
pub(crate) enum UnifiedCardLine {
    Thread {
        /// Its session row carries its place in the Unified tree (gx-core `RowNesting`).
        card: Box<UnifiedCard>,
        /// The lane group that holds its row, which the row's drag, hover buttons and menu use.
        group: Arc<NativeSidebarGroup>,
    },
    /// The "N older threads" / "Hide older threads" row of a coordinator.
    Older(OlderThreadsRow),
}

#[derive(Clone, Debug)]
pub(crate) struct UnifiedShelfView {
    pub(crate) shelf: UnifiedShelf,
    pub(crate) cards: Arc<Vec<UnifiedCard>>,
}

/// One project's header and what sits under it, while Group by Project is on.
#[derive(Clone, Debug)]
pub(crate) struct UnifiedGroupView {
    pub(crate) repo_key: String,
    pub(crate) label: String,
    /// Pinned then the rest, in the order they last came back to the user.
    pub(crate) cards: Arc<Vec<UnifiedCard>>,
    /// Its own Working, Snoozed and Parked; an empty shelf is left out.
    pub(crate) shelves: Vec<UnifiedShelfView>,
    pub(crate) count: usize,
    /// The user swiped to it in Ghostex Flow, which brings no cards into the list.
    pub(crate) swiped_to: bool,
    /// It is only its folded header, listed while they are there.
    pub(crate) passing: bool,
    /// Its icon, which its first card has otherwise.
    pub(crate) icon: Option<ProjectMark>,
    /// The computers that have the project, as `(name, machine id)`, for the header's tooltip
    /// (groups.rs): only when it is on more than one, or only on another one.
    pub(crate) machines: Vec<(String, String)>,
}

/// A project's heading inside a status group, while Group by Project is on: its tile, name, count
/// and "+", never folded or dragged.
#[derive(Clone, Debug)]
pub(crate) struct UnifiedStatusProjectView {
    pub(crate) repo_key: String,
    pub(crate) label: String,
    pub(crate) cards: Arc<Vec<UnifiedCard>>,
}

/// One group of Group sessions by tags: its header and its cards, or its projects' headings with
/// their cards while Group by Project is on.
#[derive(Clone, Debug)]
pub(crate) struct UnifiedStatusGroupView {
    pub(crate) head: UnifiedGroupHead,
    /// Top-level cards, one per coordinator tree, never its threads.
    pub(crate) count: usize,
    pub(crate) cards: Arc<Vec<UnifiedCard>>,
    pub(crate) projects: Vec<UnifiedStatusProjectView>,
}

impl UnifiedStatusGroupView {
    pub(crate) fn all_cards(&self) -> impl Iterator<Item = &UnifiedCard> {
        self.cards.iter().chain(
            self.projects
                .iter()
                .flat_map(|project| project.cards.iter()),
        )
    }
}

/// The whole Unified sidebar.
#[derive(Clone, Debug, Default)]
pub(crate) struct UnifiedSidebarSnapshot {
    /// Sessions never sent a message that hold unsent text, newest first, above everything.
    pub(crate) drafts: Arc<Vec<UnifiedCard>>,
    /// Pinned then the rest, in the order they last came back to the user.
    pub(crate) list: Arc<Vec<UnifiedCard>>,
    /// Working, Snoozed and Parked, in that order; an empty shelf is left out.
    pub(crate) shelves: Vec<UnifiedShelfView>,
    /// While Group by Project is on, the whole list; `list` and `shelves` are empty then.
    pub(crate) groups: Vec<UnifiedGroupView>,
    /// While Group sessions by tags is on: the pinned cards above the groups, then
    /// `status_groups`, then `ungrouped` (cards no enabled entry applies to, unheaded), then
    /// `shelves` (Snoozed and Parked). `list` and `groups` are empty then.
    pub(crate) pinned: Arc<Vec<UnifiedCard>>,
    pub(crate) status_groups: Vec<UnifiedStatusGroupView>,
    pub(crate) ungrouped: Arc<Vec<UnifiedCard>>,
    pub(crate) options: UnifiedFilterOptions,
    pub(crate) filter: UnifiedFilter,
    /// Sessions before the filter.
    pub(crate) total: usize,
    /// Some machine has a project, so an empty list is not the first run.
    pub(crate) has_projects: bool,
    /// The icons of the picked repositories that have one, for their chips.
    pub(crate) repo_icons: std::collections::HashMap<String, ProjectMark>,
    /// The project whose Project sidebar menu each repository's row opens: its main checkout, on
    /// this computer when it has one, as a sidebar group id.
    pub(crate) repo_menu_groups: std::collections::HashMap<String, String>,
    /// The machine whose Spaces the Project sidebar's Space menu acts on (its selected machine).
    pub(crate) space_menu_machine: String,
    /// The name of the Space the list is scoped to, while Spaces is on (gx-core
    /// `unified_space_scope`).
    pub(crate) space: Option<String>,
    /// When the list is next built again on its own (gx-core `UnifiedSidebarView::deadline_ms`).
    pub(crate) deadline_ms: Option<i64>,
}

impl UnifiedSidebarSnapshot {
    pub(crate) fn is_empty(&self) -> bool {
        self.drafts.is_empty()
            && self.list.is_empty()
            && self.shelves.is_empty()
            && self.groups.is_empty()
            && self.pinned.is_empty()
            && self.status_groups.is_empty()
            && self.ungrouped.is_empty()
    }

    /// Whether any card shows a running timer, so the list redraws once a second.
    pub(crate) fn has_running_timer(&self) -> bool {
        self.drafts
            .iter()
            .chain(self.list.iter())
            .chain(self.shelves.iter().flat_map(|shelf| shelf.cards.iter()))
            .chain(self.groups.iter().flat_map(|group| {
                group
                    .cards
                    .iter()
                    .chain(group.shelves.iter().flat_map(|shelf| shelf.cards.iter()))
            }))
            .chain(self.pinned.iter())
            .chain(
                self.status_groups
                    .iter()
                    .flat_map(UnifiedStatusGroupView::all_cards),
            )
            .chain(self.ungrouped.iter())
            .any(|card| {
                card.status == Some(UnifiedStatus::Working)
                    || card.row.timing.quota_resets_at_ms.is_some()
                    || card.lines.iter().any(|line| {
                        matches!(line, UnifiedCardLine::Thread { card, .. }
                            if card.status == Some(UnifiedStatus::Working)
                                || card.row.timing.quota_resets_at_ms.is_some())
                    })
            })
    }
}
