//! Coordinator trees: each thread drawn right under its coordinator.
//!
//! CDXC:Coordinators 2026-10-07 SEE-ALSO: the user's decision in packages/gx-chat-core/src/extras/coordinator_threads.rs ("show the working or the active in the last 2 hours", "Don't actually 'hide' them please"). An expanded coordinator lists its threads that are working, waiting, or were active in the last two hours (and the one in `OpenedLast`), newest first and at most ten unless more are active (`worker_order.rs`, which keeps that order between two sorts); the older ones, resolved threads included, wait behind one "N older threads" row at the end of its children. That row and the coordinator's fold change only when the user clicks them, and folding the coordinator puts the row back; opening the coordinator's own chat changes neither, and opening a thread unfolds its coordinator (the 2026-10-01 decision below) but never lists the older threads. A folded coordinator shows no threads, and its badge counts what it lists.
//! SEE-ALSO: server/src/coordinators/presentation.rs (the fields), view.rs `RowNesting`, apps/desktop/src/app/native_sidebar/threads.rs (the "N older threads" row), packages/gx-chat-core/src/extras/coordinator_threads.rs (the chat panel's twin rule).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::keys::SessionKey;

use super::inputs::{OpenedLast, SectionId};
use super::ordering::{is_snoozed, section_of};
use super::view::{FoldedStatus, NeedsYou, RowNesting, SessionRow, SessionView, ThreadTally};
use super::worker_order::{crew_order, CrewOrder, WorkerFacts, WorkerOrder};

/// How long after its last activity a thread that neither works nor waits is still listed.
const RECENT_THREAD_MS: i64 = 2 * 60 * 60 * 1000;

pub(super) fn is_busy_thread(row: &SessionRow) -> bool {
    matches!(row.thread_state.as_deref(), Some("working" | "waiting")) || row.activity == "working"
}

/// A thread whose work is over: its PR is merged (or its worktree was cleaned up for it), and it
/// neither works nor waits on the user.
///
/// CDXC:WorkMode 2026-11-20 SEE-ALSO: the user's decision in server/src/server/work_cleanup_threads.rs (Q4286, C): finished threads fold away behind the coordinator's older-threads row however recently they were active, and the row reads "N finished threads" while every thread it holds is finished.
pub(crate) fn is_finished_thread(row: &SessionRow) -> bool {
    // A subworker has no PR to wait for: it is finished once it rests, unseen reply or not.
    if row.is_subworker {
        return !is_busy_thread(row)
            && !row.needs_user_only
            && !matches!(
                row.needs_you(),
                Some(NeedsYou::Approval | NeedsYou::Question)
            );
    }
    !is_busy_thread(row)
        && row.needs_you().is_none()
        && !row.finished_turn_held
        && row
            .work
            .as_ref()
            .is_some_and(super::work::SessionWork::is_finished)
}

/// A thread an expanded coordinator lists without its "N older threads" row.
pub(crate) fn is_recent_thread(row: &SessionRow, now_ms: u64) -> bool {
    if row.is_subworker {
        return !is_finished_thread(row);
    }
    is_busy_thread(row)
        || (!is_finished_thread(row)
            && row
                .timing
                .last_interaction_ms
                .is_some_and(|at| at + RECENT_THREAD_MS > now_ms as i64))
}

/// The banner's kept threads: how many, and every reason they were kept for
/// (`CleanupKept::bit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptTally {
    pub count: u16,
    pub reasons: u8,
}

impl KeptTally {
    pub(crate) fn add(&mut self, reason: super::work::CleanupKept) {
        self.reasons |= reason.bit();
        self.count = self.count.saturating_add(1);
    }
}

/// A thread whose merged-PR offer its coordinator's banner answers (`RowNesting::cleanup_offers`):
/// its computer answers it for all the coordinator's threads at once, and it runs on the
/// coordinator's computer, which is the one that answers.
pub(crate) fn offer_in_banner(thread: &SessionRow, coordinator: &SessionRow) -> bool {
    thread
        .work
        .as_ref()
        .is_some_and(|work| work.offer_cleanup && work.offer_cleanup_all)
        && match (&thread.key, &coordinator.key) {
            (Some(thread), Some(coordinator)) => thread.machine == coordinator.machine,
            _ => false,
        }
}

/// When an idle thread stops being recent, so the list is rebuilt then.
pub(crate) fn recent_thread_deadline_ms(row: &SessionRow) -> Option<i64> {
    if row.coordinator_parent.is_none() || is_busy_thread(row) {
        return None;
    }
    row.timing
        .last_interaction_ms
        .map(|at| at + RECENT_THREAD_MS)
}

/// Whether a thread counts as working on its coordinator's crew badge. A session linked to a lead
/// has no coordinator thread state, so its own activity stands in.
fn counts_as_working(row: &SessionRow) -> bool {
    if row.thread_state.is_some() || !row.lead_linked {
        return row.thread_state.as_deref() == Some("working");
    }
    row.activity == "working"
}

/// Every coordinator's threads among `rows`, by state. A row listed twice (a project's own rows and
/// a group's members) counts once.
pub(crate) fn tally_threads<'a>(
    rows: impl Iterator<Item = &'a Arc<SessionRow>>,
    now_ms: u64,
) -> HashMap<SessionKey, ThreadTally> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut tallies: HashMap<SessionKey, ThreadTally> = HashMap::new();
    let mut parents: HashMap<&SessionKey, &SessionKey> = HashMap::new();
    let mut approvals: Vec<&SessionKey> = Vec::new();
    let mut working: Vec<&SessionKey> = Vec::new();
    let bump = |count: &mut u16| *count = count.saturating_add(1);
    for row in rows {
        let Some(parent) = row.coordinator_parent.as_ref() else {
            continue;
        };
        if row.is_browser || !seen.insert(row.sidebar_session_id.as_str()) {
            continue;
        }
        if let Some(key) = row.key.as_ref() {
            parents.insert(key, parent);
        }
        if row.thread_state.as_deref() != Some("done") && row.awaiting_approval && !row.muted {
            approvals.push(parent);
        }
        let tally = tallies.entry(parent.clone()).or_default();
        if is_recent_thread(row, now_ms) {
            bump(&mut tally.total);
        }
        if counts_as_working(row) {
            bump(&mut tally.working);
        }
        tally.needs_you |= row.thread_state.as_deref() != Some("done")
            && row.is_worker()
            && row.worker_needs_you();
        if row.thread_state.as_deref() != Some("done") && row.is_worker() && row.worker_is_working()
        {
            working.push(parent);
        }
    }
    // A session waiting for approval counts on every orchestrator above it, so a nested
    // orchestrator's stuck thread turns the top crew badge red too (CDXC:SessionStatus 2026-10-27
    // in view.rs).
    let parent_of = |key: &SessionKey| parents.get(key).copied();
    for parent in approvals {
        for key in with_ancestors(parent, parent_of) {
            bump(&mut tallies.entry(key.clone()).or_default().approval);
        }
    }
    for parent in working {
        for key in with_ancestors(parent, parent_of) {
            tallies.entry(key.clone()).or_default().crew_working = true;
        }
    }
    tallies
}

/// [`SessionRow::hold_finished_turn`] on every coordinator with a worker that works.
pub(super) fn hold_finished_turns(
    plans: &mut [super::groups::GroupPlan],
    tallies: &HashMap<SessionKey, ThreadTally>,
) {
    for row in plans.iter_mut().flat_map(|plan| &mut plan.rows) {
        let held = row.row.has_unseen_finished_turn()
            && row.row.counts_its_crew()
            && (row.row.key.as_ref())
                .and_then(|key| tallies.get(key))
                .is_some_and(|tally| tally.crew_working);
        if held {
            Arc::make_mut(&mut row.row).hold_finished_turn();
        }
    }
}

/// `first` and everything above it. The walk stops at a loop or past any real depth.
pub(super) fn with_ancestors<'a, K: PartialEq>(
    first: &'a K,
    parent_of: impl Fn(&K) -> Option<&'a K>,
) -> Vec<&'a K> {
    let mut visited: Vec<&K> = Vec::new();
    let mut next = Some(first);
    while let Some(key) = next.filter(|key| !visited.contains(key) && visited.len() < 32) {
        visited.push(key);
        next = parent_of(key);
    }
    visited
}

/// Every coordinator's title, by its key, over all rows (a thread can sit in another group than
/// its coordinator: a thread in a worktree project listed on its own is in that worktree's group).
pub(crate) fn coordinator_titles<'a>(
    rows: impl Iterator<Item = &'a Arc<SessionRow>>,
) -> HashMap<SessionKey, String> {
    rows.filter(|row| row.is_coordinator)
        .filter_map(|row| Some((row.key.clone()?, row.display_title.clone())))
        .collect()
}

/// The coordinator a row is a thread of, when the row is not drawn inside its coordinator's tree:
/// its coordinator's title, or an empty title when that coordinator is not listed anywhere (it was
/// closed). `None` for a nested thread, a lead's linked session and every other row.
///
/// CDXC:Coordinators 2026-11-25 WHY:
/// A user could not tell which sessions were a coordinator's workers when one was drawn flat. Since the same day's decision in server/src/coordinators/thread_shelves.rs a thread is always drawn under its coordinator whenever the list shows that coordinator (in any group of the same computer, `thread_fold.rs`), so the only threads left apart are those whose coordinator the list does not show: it was closed and its project has no other coordinator to stand in for it (CDXC:Coordinators 2026-12-30 DECISION in server/src/coordinators/left_workers.rs), or it sits in a Space or a filter that hides it. Such a row carries a thread mark that names its coordinator (apps/desktop/src/app/native_sidebar/threads.rs `thread_apart_mark`); a nested thread's tree line already says it.
pub(crate) fn thread_drawn_apart(
    row: &SessionRow,
    nesting: &RowNesting,
    coordinator_titles: &HashMap<SessionKey, String>,
) -> Option<String> {
    if nesting.depth > 0 || row.lead_linked || row.is_browser {
        return None;
    }
    let parent = row.coordinator_parent.as_ref()?;
    Some(coordinator_titles.get(parent).cloned().unwrap_or_default())
}

/// Deeper trees are drawn flat past this, so a coordinator of coordinators still reads as a tree
/// without running out of row width.
pub(crate) const MAX_DEPTH: u8 = 3;
// `RowNesting::passing_lines` keeps one bit per level.
const _: () = assert!(MAX_DEPTH < u8::BITS as u8);

/// The `RowNesting::passing_lines` a row at `depth` hands to the rows directly under it: the ones
/// that run past the row itself, plus its own level's line while a sibling of it follows.
pub(crate) fn passing_lines_below(passing_lines: u8, depth: u8, last: bool) -> u8 {
    if depth > 0 && !last {
        passing_lines | (1 << depth)
    } else {
        passing_lines
    }
}

/// Where one row of a coordinator tree is drawn: its depth (capped at [`MAX_DEPTH`]), whether
/// its tree line ends at it, the lines of outer levels that run past it, and the ones it hands to
/// its threads and its "N older threads" row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct TreeSpot {
    pub depth: u8,
    pub last: bool,
    pub passing_lines: u8,
    pub lines_below: u8,
}

/// One step of [`lay_out_tree`]'s walk: a row, and later the end of its threads (where its
/// "N older threads" row goes).
pub(crate) enum TreeStep<N> {
    Row(N, TreeSpot),
    Done(N, TreeSpot),
}

/// What [`lay_out_tree`] reads about a row: its threads in order, how many of the first ones are
/// drawn (the rest wait behind its "N older threads" row), and whether it shows them (not folded).
pub(crate) struct TreeChildren<N> {
    pub list: Vec<N>,
    pub drawn: usize,
    pub open: bool,
}

/// The coordinator tree's layout, shared by the Project sidebar (`nest_threads`) and the Unified
/// sidebar (`UnifiedRow::drawn_lines`), so both draw the same depths and tree lines. Walks `node`
/// and its threads depth first, handing each row's place to `visit`.
pub(crate) fn lay_out_tree<N: Copy>(
    node: N,
    mut spot: TreeSpot,
    children: &impl Fn(N) -> TreeChildren<N>,
    visit: &mut impl FnMut(TreeStep<N>),
) {
    let threads = children(node);
    spot.lines_below = passing_lines_below(spot.passing_lines, spot.depth, spot.last);
    // Past the depth limit the row's threads are drawn at its own level, so the line it would
    // end runs on to them; the line the threads take is still the one handed down above.
    if spot.depth == MAX_DEPTH && threads.open && threads.drawn > 0 {
        spot.last = false;
    }
    visit(TreeStep::Row(node, spot));
    for (position, child) in threads.list.iter().enumerate() {
        lay_out_tree(
            *child,
            TreeSpot {
                depth: (spot.depth + 1).min(MAX_DEPTH),
                last: position + 1 == threads.drawn,
                passing_lines: spot.lines_below,
                lines_below: 0,
            },
            children,
            visit,
        );
    }
    visit(TreeStep::Done(node, spot));
}

/// CDXC:Coordinators 2026-11-25 SEE-ALSO: the user's decision in server/src/coordinators/thread_shelves.rs ("they always appear below it. and no parking/pinning for those"). A coordinator's thread nests even when parked or snoozed (gxserver takes threads off those shelves, but a computer on an older gxserver can still send one); a lead's linked session still leaves the tree while parked or snoozed.
fn is_nestable_thread(session: &SessionView, enable_parking: bool, now_ms: u64) -> bool {
    let row = &session.row;
    row.stays_under_coordinator()
        || (row.coordinator_parent.is_some()
            && !row.is_browser
            && !(enable_parking && row.is_parked)
            && !is_snoozed(row, now_ms))
}

/// Reorders a group's rows (already in display order) so each thread follows its coordinator, its
/// listed threads before its older ones, and returns the section each row is drawn under: a thread
/// takes its coordinator's. Also returns the order it drew each unfolded coordinator's workers in,
/// which is the one in `kept` where that has it (`worker_order.rs`); `resting` is a coordinator whose
/// threads another heading folds. The threads of a coordinator in `collapsed` (sidebar row ids), and the
/// older threads of one not in `older_shown`, stay in the list, marked folded, so the headers above
/// still count them.
///
/// CDXC:Coordinators 2026-10-01 DECISION:
/// User: "I want to be able to collapse the coordinator's row by clicking on a button next to it." A chevron on the coordinator row folds its threads away and unfolds them, remembered per coordinator across restarts with the rest of the sidebar's collapse state. A folded coordinator still shows its badge (count and tint), its threads still count toward the section and project headers, revealing one of its threads unfolds it, and for a drop the folded block is just the coordinator row.
pub(crate) fn nest_threads(
    sessions: Vec<SessionView>,
    enable_parking: bool,
    group_working: bool,
    held: &HashSet<String>,
    collapsed: &BTreeSet<String>,
    older_shown: &BTreeSet<String>,
    opened: &OpenedLast,
    kept: &WorkerOrder,
    resting: Option<&str>,
    now_ms: u64,
) -> (Vec<SessionView>, Vec<SectionId>, WorkerOrder) {
    let base_sections: Vec<SectionId> = sessions
        .iter()
        .map(|session| {
            let group_working = group_working && !held.contains(&session.row.sidebar_session_id);
            section_of(&session.row, enable_parking, group_working, now_ms)
        })
        .collect();
    let coordinators: HashMap<&SessionKey, usize> = sessions
        .iter()
        .enumerate()
        .filter(|(_, session)| session.row.is_coordinator || session.row.is_lead)
        .filter_map(|(index, session)| session.row.key.as_ref().map(|key| (key, index)))
        .collect();
    if coordinators.is_empty() {
        return (sessions, base_sections, WorkerOrder::default());
    }
    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut parent_of: Vec<Option<usize>> = vec![None; sessions.len()];
    for (index, session) in sessions.iter().enumerate() {
        if !is_nestable_thread(session, enable_parking, now_ms) {
            continue;
        }
        let Some(parent) = session
            .row
            .coordinator_parent
            .as_ref()
            .and_then(|parent| coordinators.get(parent).copied())
            .filter(|parent| *parent != index)
        else {
            continue;
        };
        children.entry(parent).or_default().push(index);
        parent_of[index] = Some(parent);
    }
    if children.is_empty() {
        return (sessions, base_sections, WorkerOrder::default());
    }
    // A cycle (two coordinators that are each other's thread) would never reach a root; such rows
    // stay top-level.
    let reaches_root = |parent_of: &[Option<usize>], mut index: usize| {
        for _ in 0..=parent_of.len() {
            match parent_of[index] {
                Some(parent) => index = parent,
                None => return true,
            }
        }
        false
    };
    for index in 0..sessions.len() {
        if parent_of[index].is_some() && !reaches_root(&parent_of, index) {
            parent_of[index] = None;
        }
    }
    children.retain(|_, list| {
        list.retain(|child| parent_of[*child].is_some());
        !list.is_empty()
    });
    let is_older: Vec<bool> = sessions
        .iter()
        .map(|session| !opened.lists(session) && !is_recent_thread(&session.row, now_ms))
        .collect();
    let shows_older: Vec<bool> = sessions
        .iter()
        .map(|session| older_shown.contains(&session.row.sidebar_session_id))
        .collect();

    let is_collapsed: Vec<bool> = sessions
        .iter()
        .enumerate()
        .map(|(index, session)| {
            children.contains_key(&index) && collapsed.contains(&session.row.sidebar_session_id)
        })
        .collect();

    // Each row's place in the tree (`lay_out_tree`), then its section and folds: a thread takes
    // its coordinator's section, and is folded when a coordinator above it is folded or it waits
    // behind its coordinator's "N older threads" row.
    // A lead (lead links) folds like a coordinator but has no "N older threads" row, so all its
    // linked sessions stay listed while it is open; only its finished subworkers wait behind one.
    let lead_parent: Vec<bool> = sessions
        .iter()
        .map(|session| session.row.is_lead && !session.row.is_coordinator)
        .collect();
    let is_subworker: Vec<bool> = sessions
        .iter()
        .map(|session| session.row.is_subworker)
        .collect();
    let mut crews: HashMap<usize, Arc<CrewOrder>> = HashMap::new();
    for (&parent, list) in &children {
        let id = sessions[parent].row.sidebar_session_id.as_str();
        // What a folded one above hides is not sorted either. No loops: they stand on their own.
        let undrawn = std::iter::successors(Some(parent), |at| parent_of[*at]).any(|at| {
            is_collapsed[at] || resting == Some(sessions[at].row.sidebar_session_id.as_str())
        });
        if lead_parent[parent] || undrawn {
            continue;
        }
        let workers: Vec<(&str, WorkerFacts)> = list
            .iter()
            .map(|child| {
                let facts = subtree_facts(*child, &sessions, &children, opened, now_ms);
                (sessions[*child].row.sidebar_session_id.as_str(), facts)
            })
            .collect();
        crews.insert(parent, crew_order(kept.get(id), &workers, now_ms));
    }
    let id_of = |index: usize| sessions[index].row.sidebar_session_id.as_str();
    let tucks = |parent: usize, child: usize| match crews.get(&parent) {
        Some(crew) => !crew.lists(id_of(child)),
        None => (!lead_parent[parent] || is_subworker[child]) && is_older[child],
    };
    let hidden = |parent: usize, child: usize| !shows_older[parent] && tucks(parent, child);
    // Only move children hidden behind "N older threads" after the drawn ones so `lay_out_tree`
    // marks the last drawn child cleanly; leads and coordinators with older threads shown hide
    // nothing, so clicking a row never jumps it to the top of its group (#725).
    let place = |parent: usize, child: usize| {
        crews
            .get(&parent)
            .map_or(0, |crew| crew.place(id_of(child)))
    };
    for (&parent, list) in children.iter_mut() {
        list.sort_by_key(|child| (hidden(parent, *child), place(parent, *child)));
    }
    let threads_of = |index: usize| {
        let list = children.get(&index).cloned().unwrap_or_default();
        let drawn = list.iter().filter(|child| !hidden(index, **child)).count();
        TreeChildren {
            list,
            drawn,
            open: !is_collapsed[index],
        }
    };
    let mut order: Vec<(usize, TreeSpot)> = Vec::with_capacity(sessions.len());
    for (index, parent) in parent_of.iter().enumerate() {
        if parent.is_none() {
            lay_out_tree(index, TreeSpot::default(), &threads_of, &mut |step| {
                if let TreeStep::Row(index, spot) = step {
                    order.push((index, spot));
                }
            });
        }
    }
    let mut section_of_row = base_sections.clone();
    let mut folded_of = vec![false; sessions.len()];
    let mut older_hidden_of = vec![false; sessions.len()];
    for (index, _) in &order {
        if let Some(parent) = parent_of[*index] {
            section_of_row[*index] = section_of_row[parent];
            older_hidden_of[*index] = hidden(parent, *index);
            folded_of[*index] =
                folded_of[parent] || is_collapsed[parent] || older_hidden_of[*index];
        }
    }

    // The drawn row that stands for the focused thread when a folded coordinator hides it: its
    // nearest ancestor that is drawn.
    let holds_active = sessions
        .iter()
        .position(|session| session.is_focused)
        .filter(|focused| folded_of[*focused])
        .and_then(|focused| {
            let mut ancestor = parent_of[focused]?;
            while folded_of[ancestor] {
                ancestor = parent_of[ancestor]?;
            }
            Some(ancestor)
        });

    // The coordinators above the focused thread, at any depth, whether or not a fold hides it.
    let mut active_above = std::collections::HashSet::new();
    if let Some(focused) = sessions.iter().position(|session| session.is_focused) {
        let mut next = parent_of[focused];
        while let Some(ancestor) = next {
            if !active_above.insert(ancestor) {
                break;
            }
            next = parent_of[ancestor];
        }
    }

    // The stack a row with threads draws, folded or not: a lead's linked sessions with its own
    // status, and the red dot while a worker under it waits on the user alone; a worker's own dot
    // never here: its own row draws only its yellow working dot (CDXC:Coordinators 2026-12-07 in
    // view.rs `SessionRow::is_worker`). No red dot while a
    // worker waits for approval: the crew badge is red then and says it already (`tally_threads`).
    // A coordinator draws the yellow dot while a worker under it works and none waits on the user
    // (`SessionRow::crew_working_dot`).
    let team_status: HashMap<usize, FoldedStatus> = (0..sessions.len())
        .filter(|index| children.contains_key(index))
        .map(|index| {
            let mut status = FoldedStatus::default();
            let mut linked = false;
            let mut workers_need_you = false;
            let mut workers_working = false;
            let mut badge_is_red = false;
            let mut stack: Vec<usize> = children
                .get(&index)
                .into_iter()
                .flatten()
                .copied()
                .collect();
            while let Some(next) = stack.pop() {
                let row = &sessions[next].row;
                if row.thread_state.as_deref() != Some("done") {
                    if row.is_worker() {
                        workers_need_you |= row.worker_needs_you();
                        workers_working |= row.worker_is_working();
                        badge_is_red |= row.awaiting_approval && !row.muted;
                    } else {
                        status.add(row);
                        linked = true;
                    }
                }
                stack.extend(children.get(&next).into_iter().flatten().copied());
            }
            if linked {
                status.add(&sessions[index].row);
            } else if let Some(dot) = sessions[index]
                .row
                .crew_working_dot(workers_working, workers_need_you)
            {
                status = dot;
            }
            status.approval |= workers_need_you && !badge_is_red;
            if sessions[index].row.muted {
                status = FoldedStatus::default();
            }
            (index, status)
        })
        .collect();

    // The coordinator banner's counts over its direct threads, folded or not (a lead has none).
    let mut banner: HashMap<usize, (u16, u16, u16)> = HashMap::new();
    let mut kept: HashMap<usize, KeptTally> = HashMap::new();
    let mut in_banner = vec![false; sessions.len()];
    for (parent, list) in &children {
        if lead_parent[*parent] {
            continue;
        }
        let counts = banner.entry(*parent).or_default();
        for child in list {
            let row = &sessions[*child].row;
            if offer_in_banner(row, &sessions[*parent].row) {
                in_banner[*child] = true;
                counts.0 = counts.0.saturating_add(1);
                if let Some(reason) = row.work.as_ref().and_then(|work| work.auto_kept) {
                    kept.entry(*parent).or_default().add(reason);
                }
            }
            if let Some(undo) = row.work.as_ref().and_then(|work| work.auto_cleaned) {
                counts.1 = counts.1.saturating_add(1);
                if undo {
                    counts.2 = counts.2.saturating_add(1);
                }
            }
        }
    }

    let is_finished: Vec<bool> = sessions
        .iter()
        .map(|session| is_finished_thread(&session.row))
        .collect();
    let tucked: HashSet<usize> = children
        .iter()
        .flat_map(|(parent, list)| list.iter().map(move |child| (*parent, *child)))
        .filter(|(parent, child)| tucks(*parent, *child))
        .map(|(_, child)| child)
        .collect();
    let mut order_used = WorkerOrder::default();
    for (parent, crew) in &crews {
        order_used.keep(id_of(*parent).to_string(), Arc::clone(crew));
    }
    let mut sessions: Vec<Option<SessionView>> = sessions.into_iter().map(Some).collect();
    let mut nested = Vec::with_capacity(order.len());
    let mut sections = Vec::with_capacity(order.len());
    for (index, spot) in order {
        let Some(mut session) = sessions[index].take() else {
            continue;
        };
        session.nesting = RowNesting {
            depth: spot.depth,
            last_child: spot.depth > 0 && spot.last,
            passing_lines: spot.passing_lines,
            lines_below: spot.lines_below,
            thread_count: children
                .get(&index)
                .map_or(0, |list| u16::try_from(list.len()).unwrap_or(u16::MAX)),
            collapsed: is_collapsed[index],
            folded: folded_of[index],
            older_threads: children.get(&index).map_or(0, |list| {
                u16::try_from(list.iter().filter(|child| tucked.contains(*child)).count())
                    .unwrap_or(u16::MAX)
            }),
            older_are_subworkers: children.get(&index).is_some_and(|list| {
                list.iter()
                    .all(|child| is_subworker[*child] || !tucked.contains(child))
            }),
            older_threads_shown: shows_older[index],
            finished_threads: children.get(&index).map_or(0, |list| {
                u16::try_from(
                    list.iter()
                        .filter(|child| tucked.contains(*child) && is_finished[**child])
                        .count(),
                )
                .unwrap_or(u16::MAX)
            }),
            cleanup_offers: banner.get(&index).map_or(0, |counts| counts.0),
            auto_cleaned: banner.get(&index).map_or(0, |counts| counts.1),
            auto_cleaned_undo: banner.get(&index).map_or(0, |counts| counts.2),
            auto_kept: kept.get(&index).map_or(0, |kept| kept.count),
            auto_kept_reasons: kept.get(&index).map_or(0, |kept| kept.reasons),
            cleanup_in_banner: in_banner[index],
            older_hidden: older_hidden_of[index],
            contains_active_session: holds_active == Some(index),
            holds_active_below: active_above.contains(&index),
            folded_status: if is_collapsed[index] {
                team_status.get(&index).copied().unwrap_or_default()
            } else {
                FoldedStatus::default()
            },
            team_status: team_status.get(&index).copied().unwrap_or_default(),
            ..RowNesting::default()
        };
        nested.push(session);
        sections.push(section_of_row[index]);
    }
    (nested, sections, order_used)
}

/// A worker's facts with those of the threads under it, which move with it.
fn subtree_facts(
    index: usize,
    sessions: &[SessionView],
    children: &HashMap<usize, Vec<usize>>,
    opened: &OpenedLast,
    now_ms: u64,
) -> WorkerFacts {
    let session = &sessions[index];
    let mut facts = WorkerFacts::of(&session.row, opened.lists(session), now_ms);
    for child in children.get(&index).into_iter().flatten() {
        facts.add(subtree_facts(*child, sessions, children, opened, now_ms));
    }
    facts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::MachineId;

    fn key(session_id: &str) -> SessionKey {
        SessionKey {
            machine: MachineId::Local,
            project_id: "p1".to_string(),
            session_id: session_id.to_string(),
        }
    }

    fn row(session_id: &str, activity: &str, parent: Option<&str>) -> SessionView {
        SessionView {
            row: Arc::new(SessionRow {
                sidebar_session_id: format!("combined-session:p1:{session_id}"),
                key: Some(key(session_id)),
                activity: activity.to_string(),
                is_coordinator: parent.is_none(),
                coordinator_parent: parent.map(key),
                ..SessionRow::default()
            }),
            is_focused: false,
            is_visible: false,
            is_multi_selected: false,
            nesting: RowNesting::default(),
            machine_fold: None,
            thread_of: None,
            crew_working: false,
        }
    }

    fn nest(sessions: Vec<SessionView>, collapsed: &[&str]) -> Vec<SessionView> {
        let collapsed = collapsed
            .iter()
            .map(|id| format!("combined-session:p1:{id}"))
            .collect();
        nest_threads(
            sessions,
            false,
            false,
            &HashSet::new(),
            &collapsed,
            &BTreeSet::new(),
            &OpenedLast::default(),
            &WorkerOrder::default(),
            None,
            0,
        )
        .0
    }

    /// A coordinator never carries its workers' dots, folded or open, only the red dot while one
    /// of them (at any depth) waits on the user alone (CDXC:Coordinators 2026-12-07 in view.rs
    /// `SessionRow::is_worker`).
    #[test]
    fn coordinator_carries_only_the_red_dot_its_workers_need_you_for() {
        let sessions = || {
            vec![
                row("lead", "idle", None),
                row("working", "working", Some("lead")),
                {
                    let mut done = row("done", "attention", Some("lead"));
                    Arc::make_mut(&mut done.row).is_coordinator = true;
                    done
                },
                {
                    let mut asking = row("asking", "attention", Some("done"));
                    Arc::make_mut(&mut asking.row).pending_question_count = 1;
                    asking
                },
            ]
        };
        let by_id = |rows: &[SessionView], id: &str| {
            rows.iter()
                .find(|session| session.row.sidebar_session_id.ends_with(&format!(":{id}")))
                .unwrap()
                .nesting
        };
        // A worker working: the yellow dot on its coordinator, folded or open (2026-12-05).
        let yellow = FoldedStatus {
            working: true,
            ..FoldedStatus::default()
        };
        let folded = nest(sessions(), &["lead"]);
        assert_eq!(by_id(&folded, "lead").folded_status, yellow);
        assert!(folded
            .iter()
            .filter(|session| session.nesting.depth > 0)
            .all(|session| session.nesting.folded));
        let open = nest(sessions(), &[]);
        assert_eq!(by_id(&open, "lead").team_status, yellow);
        assert!(!by_id(&open, "done").team_status.any());

        // A worker blocked on the user alone (a sign-in, used-up accounts): the red dot on every
        // coordinator above it, folded or open.
        let mut blocked = sessions();
        Arc::make_mut(&mut blocked[3].row).needs_user_only = true;
        let red = FoldedStatus {
            approval: true,
            ..FoldedStatus::default()
        };
        assert_eq!(
            by_id(&nest(blocked.clone(), &["lead"]), "lead").folded_status,
            red
        );
        let open = nest(blocked, &[]);
        assert_eq!(by_id(&open, "lead").team_status, red);
        assert_eq!(by_id(&open, "done").team_status, red);
        assert!(!by_id(&open, "asking").team_status.any());

        // A worker waiting for approval: no red dot, since the crew badge is red (Q477).
        let mut approval = sessions();
        Arc::make_mut(&mut approval[3].row).awaiting_approval = true;
        Arc::make_mut(&mut approval[3].row).needs_user_only = true;
        assert!(!by_id(&nest(approval.clone(), &["lead"]), "lead")
            .folded_status
            .any());
        assert!(!by_id(&nest(approval, &[]), "lead").team_status.any());
    }

    /// A session waiting for approval counts on every orchestrator above it, its own and a nested
    /// orchestrator's parent alike; the working count stays per direct thread.
    #[test]
    fn approval_counts_on_every_orchestrator_above_it() {
        let rows = |approval: bool| {
            let mut sub = row("sub", "working", Some("lead")).row;
            Arc::make_mut(&mut sub).is_coordinator = true;
            Arc::make_mut(&mut sub).thread_state = Some("working".to_string());
            let mut stuck = row("stuck", "attention", Some("sub")).row;
            Arc::make_mut(&mut stuck).thread_state = Some("waiting".to_string());
            Arc::make_mut(&mut stuck).awaiting_approval = approval;
            vec![row("lead", "idle", None).row, sub, stuck]
        };
        let tallies = tally_threads(rows(true).iter(), 0);
        assert_eq!(tallies[&key("lead")].approval, 1);
        assert_eq!(tallies[&key("lead")].working, 1);
        assert_eq!(tallies[&key("sub")].approval, 1);
        assert_eq!(tallies[&key("sub")].working, 0);
        let tallies = tally_threads(rows(false).iter(), 0);
        assert_eq!(tallies[&key("lead")].approval, 0);
        assert_eq!(tallies[&key("sub")].approval, 0);
    }

    /// A nested coordinator that is the last thread of its parent but has threads of its own drawn
    /// flat beside it at the depth limit runs its line on to them; its last thread ends the line.
    /// Folded, it ends the line itself.
    #[test]
    fn last_thread_at_depth_limit_runs_its_line_on_to_its_flat_threads() {
        let coordinator = |session_id: &str, parent: &str| {
            let mut session = row(session_id, "working", Some(parent));
            Arc::make_mut(&mut session.row).is_coordinator = true;
            session
        };
        let sessions = || {
            vec![
                row("lead", "idle", None),
                coordinator("l1", "lead"),
                coordinator("l1x", "l1"),
                // Equally recent workers stand by id, so l1xx is the last one.
                row("a3", "working", Some("l1x")),
                coordinator("l1xx", "l1x"),
                row("t4", "working", Some("l1xx")),
            ]
        };
        let nesting = |rows: &[SessionView], id: &str| {
            rows.iter()
                .find(|session| session.row.sidebar_session_id.ends_with(&format!(":{id}")))
                .unwrap()
                .nesting
        };

        let open = nest(sessions(), &[]);
        let l1xx = nesting(&open, "l1xx");
        let t4 = nesting(&open, "t4");
        assert_eq!((l1xx.depth, t4.depth), (MAX_DEPTH, MAX_DEPTH));
        assert!(!l1xx.last_child);
        assert!(t4.last_child);
        // Nothing follows l1x's tree, so no line of its level runs past t4 or l1xx's older row.
        assert_eq!(t4.passing_lines & (1 << MAX_DEPTH), 0);
        assert_eq!(l1xx.passing_lines_below() & (1 << MAX_DEPTH), 0);

        let folded = nest(sessions(), &["l1xx"]);
        assert!(nesting(&folded, "l1xx").last_child);
    }
}
