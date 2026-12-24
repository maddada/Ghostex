//! A coordinator's threads that sit in another group of the same computer (another project, a
//! worktree project listed on its own, or another session group), listed under the coordinator in
//! its own group.
//!
//! CDXC:Coordinators 2026-11-16 WHY:
//! A thread is linked by session (`ghostex coordinator link`, `start-thread --project-id` or `--path`, `agents send --main-coordinator --if-none session`), and the linked session keeps running in its own project, but the Project sidebar nested threads only among the rows of one group, so a thread from another project stayed a plain row in that project while the CLI said it was the coordinator's (reported by the Kiwimake coordinator after linking a madda session). Its row now moves into the group that draws its coordinator, as a thread on another computer already does (`remote_thread_rows` in model.rs) and as the Unified sidebar's tree already nests across projects (`unified_sidebar/tree.rs`). Only the list moves: the session still runs in its own project's folder, and its menu, Files and Changes act on that project.
//! CDXC:Coordinators 2026-12-01 DECISION:
//! User, of a Ghostex AI thread in the home folder listed under No project: "this thread: Pair Android phone with Sunshine (S1u:P36lw:G4til) is worker thread of this coordinator: m7-arch (in Ghostex AI). thing is we need to show worker threads under their coordinator, not show this thread under No project. please fix". Ghostex AI's chat on each computer (`is_chief`) folds its threads under its row in the Ghostex AI group like any coordinator, from No project and every other project of its computer. The fold runs after the computers are merged (model.rs), so with computers combined another computer's threads fold under that computer's row too. Supersedes "Chief of Staff's sessions in other projects stay in those projects" (the 2026-11-16 WHY above).
//! CDXC:Coordinators 2026-11-25 SEE-ALSO: the user's decision in server/src/coordinators/thread_shelves.rs ("i want threads that are under a coordinator to not be able to be away from it. they always appear below it"). A thread in a worktree project listed on its own, or in another session group of the coordinator's project, moves under its coordinator too (it was left in its own group before); a thread already in its coordinator's group (a worktree folded into its project by Worktree sessions show in their project) stays where it is.
//! SEE-ALSO: apps/mobile/app/src/contract/coordinatorTree.ts (the phone's twin nesting).

use std::collections::HashMap;
use std::sync::Arc;

use crate::keys::SessionKey;

use super::groups::{FocusKey, GroupPlan, ProjectContextInput};
use super::placed_chats::PlacedChats;

/// The longest chain of openers a row follows into another group: a coordinator's worker's subworker.
const MAX_CHAIN: usize = 4;

/// The project each moved row came from first, by its sidebar id: a subworker in a third project
/// goes by way of its worker's, which is not its own.
type OwnProjects = HashMap<String, Option<Arc<ProjectContextInput>>>;

/// Moves each thread and subworker under the row it belongs to, wherever that one's own coordinator
/// moved it (CDXC:SubworkerSessions 2026-12-24 in view.rs `SessionRow::is_subworker`).
pub(super) fn fold_cross_project_threads(
    plans: &mut [GroupPlan],
    focus: &mut FocusKey,
    placed: &PlacedChats,
) {
    let mut own_projects = OwnProjects::new();
    for _ in 0..MAX_CHAIN {
        if !fold_once(plans, focus, placed, &mut own_projects) {
            break;
        }
    }
}

/// Moves each same-computer thread whose coordinator another plan draws into that plan, and
/// points the focus at the coordinator's group when the focused session was one of them.
fn fold_once(
    plans: &mut [GroupPlan],
    focus: &mut FocusKey,
    placed: &PlacedChats,
    own_projects: &mut OwnProjects,
) -> bool {
    let coordinators: HashMap<SessionKey, usize> = plans
        .iter()
        .enumerate()
        .flat_map(|(index, plan)| {
            plan.rows
                .iter()
                .filter(|row| row.row.folds_threads())
                .filter_map(move |row| Some((row.row.key.clone()?, index)))
        })
        .collect();
    if coordinators.is_empty() {
        return false;
    }
    let mut moves: Vec<(usize, usize, usize)> = Vec::new();
    for (from, plan) in plans.iter().enumerate() {
        for (at, row) in plan.rows.iter().enumerate() {
            let (Some(key), Some(parent)) = (&row.row.key, &row.row.coordinator_parent) else {
                continue;
            };
            if placed.apart.contains(key) {
                continue;
            }
            // Another computer's thread is already drawn under its coordinator, and a lead's linked
            // session stays in its own project; a subworker follows its opener anywhere.
            if !row.row.is_subworker && (key.machine != parent.machine || row.row.lead_linked) {
                continue;
            }
            let Some(&to) = coordinators.get(parent) else {
                continue;
            };
            if to != from {
                moves.push((from, at, to));
            }
        }
    }
    if moves.is_empty() {
        return false;
    }
    let mut moved_focus_to: Option<String> = None;
    // Taken out last row first, so the earlier positions of the same plan stay valid, then added
    // in the order their groups listed them.
    let mut taken = Vec::with_capacity(moves.len());
    for &(from, at, to) in moves.iter().rev() {
        let row = plans[from].rows.remove(at);
        if let Some(key) = row.row.key.as_ref() {
            if focus.focused_session_id.as_deref() == Some(key.session_id.as_str())
                && focus.active_group_id.as_deref() == Some(plans[from].group_id.as_str())
            {
                moved_focus_to = Some(plans[to].group_id.clone());
            }
        }
        let own = own_projects
            .entry(row.row.sidebar_session_id.clone())
            .or_insert_with(|| plans[from].project.clone());
        taken.push((to, row, own.clone()));
    }
    for (to, mut row, own_project) in taken.into_iter().rev() {
        // A row a session group and its project both list is drawn once, under its coordinator.
        let listed = plans[to]
            .rows
            .iter()
            .any(|drawn| drawn.row.sidebar_session_id == row.row.sidebar_session_id);
        if !listed {
            let there = placed.project_of_line(&plans[to].group_id);
            let there = there.or(plans[to].project.as_deref());
            let project = thread_project_label(own_project.as_deref(), there);
            if row.row.thread_project != project {
                Arc::make_mut(&mut row.row).thread_project = project;
            }
            plans[to].rows.push(row);
        }
    }
    if let Some(group_id) = moved_focus_to {
        focus.active_group_id = Some(group_id);
    }
    true
}

/// The project a moved thread's row names: its own project's, when that is not the project of the
/// group it moves into.
///
/// CDXC:Coordinators 2026-12-16 WHY:
/// Issue #1696: a thread a coordinator in project A started in project B (`start-thread --project-id`) was drawn under the coordinator with nothing saying it works in B, so it read as an A session; only Session details told. Its row now names B on a muted line under its title, as a folded worktree names its branch and a thread on another computer shows that computer's icon. A thread in No project or the home folder names nothing: Ghostex AI folds those from every project (2026-12-01 above), where the name says nothing about where the work happens.
pub(super) fn thread_project_label(
    from: Option<&ProjectContextInput>,
    to: Option<&ProjectContextInput>,
) -> Option<String> {
    let from = from?;
    if from.is_home || from.is_no_project {
        return None;
    }
    if to.is_some_and(|to| to.project_id == from.project_id) {
        return None;
    }
    let title = from.title.trim();
    (!title.is_empty()).then(|| title.to_string())
}
