//! A coordinator's threads under its card: which sessions nest under which, in what order, which
//! of them an unfolded card lists, and what a folded card says about the ones it hides.
//!
//! CDXC:Sidebar 2026-11-11 DECISION:
//! Sebastian, after the 11.4.0 Unified sidebar's crew count proved hard to find as the toggle: the Unified sidebar reuses the Project sidebar's coordinator component, "the hat at the card's start folds, the count is just a number", and of counting a coordinator's finished threads: "No, not ever, leave it out". So a card's threads are drawn with the Project sidebar's own rows and tree (`lay_out_tree` in sidebar_view/threads.rs, the row in apps/desktop/src/app/native_sidebar/sessions.rs), the hat (the fold chevron on hover) is the toggle, and the count always shows as information, never counting resolved threads (it is the fold toggle only while a pending clock owns the hat, CDXC:Coordinators 2026-11-11 in native_sidebar/threads.rs). This supersedes the "crew count as the fold toggle" part of the maintainer's 2026-11-09 decision on issue #528 ("Yes please, send it! Let's nest the threads under the coordinator's card, folded by default for everyone, with the crew count as the fold toggle. No setting needed."); the rest of it stands. It superseded the 2026-11-04 decision that left a coordinator's workers out of the Unified list (reached only from the chat's Workers list and the Project sidebar). A worker is known by the link the Project sidebar nests it by (`coordinator_parent`); a worker on another computer carries none on its own computer's row, so the copy its coordinator's computer borrows (`is_borrowed_thread`) is the one drawn, with its own computer's project, Space and branch, and its own computer's copy is dropped. Scope runs first: only sessions in the active Space and not hidden are nested, and a worker whose coordinator is not in that list is its own card. Every coordinator at any depth folds on its own, folded until its hat is clicked, and the unfolded ones are saved per client (`UnifiedSavedState::unfolded_coordinators`). Sebastian's answers on the plan: an unfolded coordinator lists its threads as the Project sidebar does, the ones busy, needing you, focused, visible or active in the last two hours, busy first, and the rest wait behind one "N older threads" row (saved per coordinator); a parked or snoozed thread is its own card on its shelf; a card whose thread needs you (approval, a question, waiting on you, stuck or failed) leaves the Moving shelf and sorts by when that thread came back. A coordinator's card never draws its workers' dots, only the red dot while one waits on the user alone, as the Project sidebar's row; a working worker's own row draws its yellow dot (CDXC:Coordinators 2026-12-07 in sidebar_view/view.rs `SessionRow::is_worker`). Nested threads count toward no shelf, total or project header; the computer tabs and Spaces count a worker only for that red dot, and Quick Access and Running Agents count sessions as before. A search or a filter that matches a thread keeps its coordinator's card and shows the path to the thread even while folded; a filter that keeps the coordinator itself leaves its fold alone, and outer shelves and project groups stay as the user left them.
//! SEE-ALSO: sidebar_view/threads.rs `nest_threads` (the Project sidebar's tree, the two-hour rule), apps/mobile/app/src/contract/unified/tree.ts (the phone's port), apps/desktop/src/app/native_sidebar/unified/threads.rs (the drawing), apps/mobile/app/src/components/sessions/unified/ (the phone's).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::keys::SessionKey;
use crate::sidebar_view::{
    crew_order, is_finished_thread, is_recent_thread, offer_in_banner, recent_thread_deadline_ms,
    session_is_snoozed, CoordinatorBadge, CrewOrder, FoldedStatus, KeptTally, OpenedLast,
    RowNesting, SessionRow, ThreadTally, WorkerFacts, WorkerOrder,
};

use super::build::{came_back_ms, machine_key, UnifiedFilter, UnifiedRow, UnifiedSettings};

/// What the user unfolded and listed, by [`unified_coordinator_key`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedFolds {
    /// Coordinators whose threads are shown (every coordinator starts folded).
    pub unfolded: BTreeSet<String>,
    /// Coordinators whose older threads are listed.
    pub older_shown: BTreeSet<String>,
    /// The row a reveal is bringing on screen (its `sidebar_session_id`): listed like a busy thread,
    /// with the threads above it, while its siblings' older threads stay tucked. Held by the client
    /// for the reveal, never saved.
    pub reveal: Option<String>,
    /// Its thread is listed like a busy one too.
    pub opened_last: OpenedLast,
    /// The order the last build left each unfolded coordinator's threads in, by
    /// [`unified_coordinator_key`], handed back by the host (`UnifiedSidebarView::worker_order`).
    pub worker_order: WorkerOrder,
}

/// The name a coordinator's fold and older-threads state are saved under: its computer, project
/// and session, so the same session id in two projects or on two computers never shares one.
pub fn unified_coordinator_key(key: &SessionKey) -> String {
    format!(
        "{}|{}|{}",
        machine_key(&key.machine),
        key.project_id,
        key.session_id
    )
}

/// What a row with threads under it draws and says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnifiedCrew {
    /// [`unified_coordinator_key`].
    pub key: String,
    /// The threads are drawn under it now: the user unfolded it, or a search or filter shows a
    /// match inside it.
    pub open: bool,
    /// The user unfolded it (what its toggle flips).
    pub unfolded: bool,
    /// Its direct threads, listed and older together: the toggle's "Show N threads".
    pub total: u16,
    /// Its direct threads an unfold lists without the older-threads row.
    pub listed: u16,
    /// Its direct threads that wait behind the "N older threads" row.
    pub older: u16,
    /// The user listed its older threads.
    pub older_shown: bool,
    /// A search or filter keeps its matching threads drawn whatever the user's fold says, so
    /// folding it only drops the saved preference.
    pub held_open: bool,
    /// Its "N older threads" (or "Hide older threads") row is drawn after its threads: it is open
    /// on its own fold, not only on the way to a match, and has older threads.
    pub older_row: bool,
    /// The crew count: approvals, else working ones, else every listed thread, grey.
    pub badge: CoordinatorBadge,
    /// Its direct threads by state, with approvals at any depth (what `badge` is made from).
    pub threads: ThreadTally,
    /// While it is not open: `team_status`.
    pub folded_status: FoldedStatus,
    /// Open or not: what it draws in place of its own dot (`RowNesting::team_status`): a
    /// coordinator only the red dot while a worker under it waits on the user alone, a lead its
    /// linked sessions' dots with its own.
    pub team_status: FoldedStatus,
    /// The focused session is under it and not drawn, so this row carries the active highlight.
    pub contains_active: bool,
    /// The focused session is one of its threads, at any depth, drawn or not
    /// (`RowNesting::holds_active_below`).
    pub active_below: bool,
    /// Its older threads that are finished (`RowNesting::finished_threads`).
    pub finished: u16,
    /// Every one of its older threads is a subworker (`RowNesting::older_are_subworkers`).
    pub older_are_subworkers: bool,
    /// What its merged-worktrees banner says (`RowNesting::cleanup_offers`, `auto_cleaned`).
    pub cleanup_offers: u16,
    pub auto_cleaned: u16,
    pub auto_cleaned_undo: u16,
    pub kept: KeptTally,
    /// The order its threads are drawn in, while it is unfolded.
    pub order: Option<Arc<CrewOrder>>,
}

impl UnifiedCrew {
    /// Its merged-worktrees banner is drawn after its threads.
    pub fn has_banner(&self) -> bool {
        self.open && (self.cleanup_offers > 0 || self.auto_cleaned > 0)
    }
}

impl UnifiedCrew {
    /// The `RowNesting` a Project sidebar coordinator row carries for the same crew, so the
    /// Unified sidebar draws its fold control, count and folded dots with the Project row's code.
    pub fn nesting(&self) -> RowNesting {
        RowNesting {
            thread_count: self.total,
            threads: self.threads,
            collapsed: !self.open,
            older_threads: if self.older_row { self.older } else { 0 },
            older_threads_shown: self.older_shown,
            finished_threads: if self.older_row { self.finished } else { 0 },
            older_are_subworkers: self.older_are_subworkers,
            cleanup_offers: self.cleanup_offers,
            auto_cleaned: self.auto_cleaned,
            auto_cleaned_undo: self.auto_cleaned_undo,
            auto_kept: self.kept.count,
            auto_kept_reasons: self.kept.reasons,
            contains_active_session: self.contains_active,
            holds_active_below: self.active_below,
            folded_status: self.folded_status,
            team_status: self.team_status,
            ..RowNesting::default()
        }
    }
}

/// A session that needs the user: approval, stuck, a question, waiting on them, or failed.
/// A resolved thread (`done`) is finished and never lifts or marks its coordinator.
pub(super) fn needs_you(row: &SessionRow) -> bool {
    if row.thread_state.as_deref() == Some("done") || row.muted {
        return false;
    }
    row.awaiting_approval
        || row.stuck
        || row.has_question()
        || (row.thread_state.as_deref() == Some("waiting") && !row.wait_snoozed)
        || row.model_selection_failed
        || row.program_status_failed
}

/// 0 needs you, 1 works, 2 the rest.
fn busy_rank(row: &SessionRow) -> u8 {
    if needs_you(row) {
        0
    } else if row.thread_state.as_deref() == Some("working") || row.activity == "working" {
        1
    } else {
        2
    }
}

/// A row hangs from no coordinator in the Unified list: parked (while parking is on) or snoozed.
/// A coordinator's own thread never does: it always shows under its coordinator
/// (CDXC:Coordinators 2026-11-25 in server/src/coordinators/thread_shelves.rs), which supersedes
/// "a parked or snoozed thread is its own card on its shelf" in the module comment above.
fn detached(row: &SessionRow, settings: UnifiedSettings, now_ms: u64) -> bool {
    !row.stays_under_coordinator()
        && ((settings.enable_session_parking && row.is_parked)
            || session_is_snoozed(row.timing.snoozed_until_ms, now_ms))
}

/// Facts about a subtree, gathered once.
#[derive(Clone, Copy, Default)]
struct Subtree {
    /// Some row in it (itself included) passes the filter.
    matched: bool,
    /// Some row in it keeps it listed: busy, needs you, recent, focused or visible.
    listed: bool,
    /// Lowest `busy_rank` in it.
    rank: u8,
}

/// Puts each worker under its coordinator. `rows` are the cards the build collected (borrowed
/// copies already swapped in); returns the top-level rows, each holding its tree, with the fold,
/// match and crew of every row filled in.
pub(super) fn nest_unified_rows(
    rows: Vec<UnifiedRow>,
    folds: &UnifiedFolds,
    filter: &UnifiedFilter,
    settings: UnifiedSettings,
    now_ms: u64,
) -> Vec<UnifiedRow> {
    let index_of: HashMap<SessionKey, usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| Some((row.session.row.key.clone()?, index)))
        .collect();
    let mut parent_of: Vec<Option<usize>> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let session = &row.session.row;
            // Both coordinator threads and lead-linked workers nest collapsed under their parent.
            if detached(session, settings, now_ms) {
                return None;
            }
            session
                .coordinator_parent
                .as_ref()
                .and_then(|parent| index_of.get(parent).copied())
                .filter(|parent| *parent != index)
        })
        .collect();
    // A loop (two coordinators that are each other's thread) never reaches a top row.
    let reaches_top = |parent_of: &[Option<usize>], mut at: usize| {
        for _ in 0..=parent_of.len() {
            match parent_of[at] {
                Some(parent) => at = parent,
                None => return true,
            }
        }
        false
    };
    // Decided on the links as they are, so every row of a loop stays a card, as the 2026-11-04
    // list kept them.
    let looped: Vec<bool> = (0..rows.len())
        .map(|index| parent_of[index].is_some() && !reaches_top(&parent_of, index))
        .collect();
    for (parent, looped) in parent_of.iter_mut().zip(looped) {
        if looped {
            *parent = None;
        }
    }
    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    for (index, parent) in parent_of.iter().enumerate() {
        if let Some(parent) = parent {
            children.entry(*parent).or_default().push(index);
        }
    }
    let mut slots: Vec<Option<UnifiedRow>> = rows.into_iter().map(Some).collect();
    let mut tops = Vec::new();
    for (index, parent) in parent_of.iter().enumerate() {
        if parent.is_none() {
            if let Some(row) = assemble(index, &mut slots, &children) {
                tops.push(row);
            }
        }
    }
    let narrowing = !filter.query.trim().is_empty();
    for top in &mut tops {
        let facts = gather(top, filter, folds, now_ms);
        // A card kept only for what is under it shows the way to the match.
        let narrowed = narrowing || !top.matched;
        lay_out(top, folds, narrowing, narrowed, facts.matched, true, now_ms);
        mark_active(top, false);
        mark_active_below(top);
        lift(top);
    }
    tops
}

/// Moves the subtree of `index` out of `slots` into one row holding its threads.
fn assemble(
    index: usize,
    slots: &mut [Option<UnifiedRow>],
    children: &HashMap<usize, Vec<usize>>,
) -> Option<UnifiedRow> {
    let mut row = slots[index].take()?;
    row.threads = children
        .get(&index)
        .into_iter()
        .flatten()
        .filter_map(|child| assemble(*child, slots, children))
        .collect();
    Some(row)
}

/// Sets each row's own `matched`, sorts every row's threads busy first, and returns the facts of
/// the subtree.
fn gather(
    row: &mut UnifiedRow,
    filter: &UnifiedFilter,
    folds: &UnifiedFolds,
    now_ms: u64,
) -> Subtree {
    row.matched = filter.keeps(row);
    let session = &row.session;
    let mut facts = Subtree {
        matched: row.matched,
        listed: (session.row.lead_linked && !session.row.is_subworker)
            || is_recent_thread(&session.row, now_ms)
            || needs_you(&session.row)
            || folds.opened_last.lists(session)
            || folds.reveal.as_deref() == Some(session.row.sidebar_session_id.as_str()),
        rank: busy_rank(&session.row),
    };
    let mut ranked: Vec<(Subtree, UnifiedRow)> = std::mem::take(&mut row.threads)
        .into_iter()
        .map(|mut child| (gather(&mut child, filter, folds, now_ms), child))
        .collect();
    ranked.sort_by(|(left_facts, left), (right_facts, right)| {
        left_facts
            .rank
            .cmp(&right_facts.rank)
            .then_with(|| right.came_back_ms.cmp(&left.came_back_ms))
            .then_with(|| {
                left.session
                    .row
                    .sidebar_session_id
                    .cmp(&right.session.row.sidebar_session_id)
            })
    });
    for (child_facts, _) in &ranked {
        facts.matched |= child_facts.matched;
        facts.listed |= child_facts.listed;
        facts.rank = facts.rank.min(child_facts.rank);
    }
    // Each child's facts ride on it for `lay_out` through `shown` (listed) and `matched`.
    row.threads = ranked
        .into_iter()
        .map(|(child_facts, mut child)| {
            child.shown = child_facts.listed;
            child.subtree_matched = child_facts.matched;
            child
        })
        .collect();
    facts
}

/// Decides, top down, which rows are open and which threads are drawn. `narrowed` is a search or
/// a filter that kept the card only for what is under it: a row the search did not match shows
/// only the threads leading to a match. On entry each child's `shown` says it is listed (not an
/// older thread) and `subtree_matched` that a match is in it.
fn lay_out(
    row: &mut UnifiedRow,
    folds: &UnifiedFolds,
    query: bool,
    narrowing: bool,
    subtree_matched: bool,
    drawn: bool,
    now_ms: u64,
) {
    row.subtree_matched = subtree_matched;
    if row.threads.is_empty() {
        row.crew = None;
        return;
    }
    let Some(key) = row.session.row.key.as_ref().map(unified_coordinator_key) else {
        return;
    };
    let unfolded = folds.unfolded.contains(&key);
    let older_shown = folds.older_shown.contains(&key);
    // This row narrows to its matches only when the search or filter did not match it itself.
    let narrowed = narrowing && !row.matched;
    let total = row.threads.len();
    let match_below = row.threads.iter().any(|child| child.subtree_matched);
    // A text search opens a folded row whose threads match, even one it matched itself (a
    // coordinator and its thread both named "API"); a filter pick that keeps the row itself leaves
    // its fold alone.
    let forced = !narrowed && query && !unfolded && match_below;
    let open = if narrowed {
        match_below
    } else {
        unfolded || forced
    };
    let lead_parent = !row.session.row.is_coordinator;
    let order = (drawn && open && !narrowed && !forced && !lead_parent)
        .then(|| sort_threads(row, folds, &key, older_shown, now_ms));
    let listed = row.threads.iter().filter(|child| child.shown).count();
    let mut tally = ThreadTally::default();
    let bump = |count: &mut u16| *count = count.saturating_add(1);
    let (mut finished, mut cleanup_offers, mut auto_cleaned, mut auto_cleaned_undo) =
        (0_u16, 0_u16, 0_u16, 0_u16);
    let mut kept = KeptTally::default();
    let mut older_are_subworkers = true;
    for child in &mut row.threads {
        let session = &child.session.row;
        if !child.shown && is_finished_thread(session) && (!lead_parent || session.is_subworker) {
            bump(&mut finished);
        }
        older_are_subworkers &= child.shown || session.is_subworker;
        if !lead_parent {
            child.cleanup_in_banner = offer_in_banner(session, &row.session.row);
            if child.cleanup_in_banner {
                bump(&mut cleanup_offers);
                if let Some(reason) = session.work.as_ref().and_then(|work| work.auto_kept) {
                    kept.add(reason);
                }
            }
            if let Some(undo) = session.work.as_ref().and_then(|work| work.auto_cleaned) {
                bump(&mut auto_cleaned);
                if undo {
                    bump(&mut auto_cleaned_undo);
                }
            }
        } else {
            child.cleanup_in_banner = false;
        }
        let session = &child.session.row;
        tally.total = tally.total.saturating_add(1);
        if session.thread_state.as_deref() == Some("working")
            || (session.lead_linked && session.activity == "working")
        {
            bump(&mut tally.working);
        }
        let listed_child = child.shown;
        child.shown = if narrowed || forced {
            child.subtree_matched
        } else if lead_parent && !session.is_subworker {
            true
        } else {
            listed_child || older_shown || (narrowing && child.subtree_matched)
        };
    }
    tally.approval = approvals_below(row);
    let mut below: Vec<&UnifiedRow> = Vec::new();
    for child in &row.threads {
        walk_tree(child, &mut below);
    }
    let team_status = crew_team_status(
        &row.session.row,
        below.iter().map(|thread| &*thread.session.row),
        tally.approval > 0,
    );
    let folded_status = if open {
        FoldedStatus::default()
    } else {
        team_status
    };
    row.crew = Some(UnifiedCrew {
        key,
        open,
        unfolded,
        total: u16::try_from(total).unwrap_or(u16::MAX),
        listed: u16::try_from(listed).unwrap_or(u16::MAX),
        older: u16::try_from(total - listed).unwrap_or(u16::MAX),
        older_shown,
        held_open: match_below && (narrowed || query),
        older_row: open && !narrowed && !forced && total > listed,
        badge: RowNesting {
            threads: tally,
            ..RowNesting::default()
        }
        .coordinator_badge(),
        threads: tally,
        folded_status,
        team_status,
        contains_active: false,
        active_below: false,
        finished,
        older_are_subworkers,
        cleanup_offers,
        auto_cleaned,
        auto_cleaned_undo,
        kept,
        order,
    });
    for child in &mut row.threads {
        let matched = child.subtree_matched;
        lay_out(
            child,
            folds,
            query,
            narrowing,
            matched,
            drawn && open,
            now_ms,
        );
    }
}

/// Puts an unfolded coordinator's threads in their order and marks the listed ones `shown`
/// (sidebar_view/worker_order.rs).
fn sort_threads(
    row: &mut UnifiedRow,
    folds: &UnifiedFolds,
    key: &str,
    older_shown: bool,
    now_ms: u64,
) -> Arc<CrewOrder> {
    let threads: Vec<(&str, WorkerFacts)> = row
        .threads
        .iter()
        .map(|child| {
            let id = child.session.row.sidebar_session_id.as_str();
            (id, thread_facts(child, folds, now_ms))
        })
        .collect();
    let order = crew_order(folds.worker_order.get(key), &threads, now_ms);
    for child in &mut row.threads {
        child.shown = order.lists(&child.session.row.sidebar_session_id);
    }
    row.threads.sort_by_key(|child| {
        let place = order.place(&child.session.row.sidebar_session_id);
        (!older_shown && !child.shown, place)
    });
    order
}

/// A thread's facts with those of the ones under it, which move with it.
fn thread_facts(row: &UnifiedRow, folds: &UnifiedFolds, now_ms: u64) -> WorkerFacts {
    let session = &row.session;
    let opened = folds.opened_last.lists(session)
        || folds.reveal.as_deref() == Some(session.row.sidebar_session_id.as_str());
    let mut facts = WorkerFacts::of(&session.row, opened, now_ms);
    for child in &row.threads {
        facts.add(thread_facts(child, folds, now_ms));
    }
    facts
}

/// Every order in use in these trees, for the host to hand back.
pub(super) fn orders_of(tops: &[UnifiedRow]) -> WorkerOrder {
    let mut used = WorkerOrder::default();
    let mut stack: Vec<&UnifiedRow> = tops.iter().collect();
    while let Some(row) = stack.pop() {
        if let Some((crew, order)) = (row.crew.as_ref())
            .filter(|crew| crew.open)
            .and_then(|crew| Some((crew, crew.order.as_ref()?)))
        {
            used.keep(crew.key.clone(), Arc::clone(order));
        }
        // What stands under a folded one is not drawn.
        if row.crew.as_ref().is_some_and(|crew| crew.open) {
            stack.extend(row.threads.iter());
        }
    }
    used
}

/// What a row with threads draws in place of its own dot (`RowNesting::team_status`), from every
/// row under it at any depth. `crew_is_red` says its crew badge is.
///
/// As the Project list's (sidebar_view/threads.rs): a lead's linked sessions with its own, and the
/// red dot while a worker under it waits on the user alone; never a worker's own dot
/// (CDXC:Coordinators 2026-12-07 in sidebar_view/view.rs `SessionRow::is_worker`), and the yellow
/// dot while a worker under it works (`SessionRow::crew_working_dot`).
fn crew_team_status<'a>(
    row: &SessionRow,
    below: impl Iterator<Item = &'a SessionRow>,
    crew_is_red: bool,
) -> FoldedStatus {
    let mut status = FoldedStatus::default();
    if row.muted {
        return status;
    }
    let mut linked = false;
    let mut workers_need_you = false;
    let mut workers_working = false;
    for thread in below.filter(|thread| thread.thread_state.as_deref() != Some("done")) {
        if thread.is_worker() {
            workers_need_you |= thread.worker_needs_you();
            workers_working |= thread.worker_is_working();
        } else {
            status.add(thread);
            linked = true;
        }
    }
    if linked {
        status.add(row);
    } else if let Some(dot) = row.crew_working_dot(workers_working, workers_need_you) {
        status = dot;
    }
    // No red dot while the crew badge is red: it says a worker waits for approval already.
    status.approval |= workers_need_you && !crew_is_red;
    status
}

/// Sessions under `row`, at any depth, waiting for approval: they turn every crew count above them
/// red, as in the Project sidebar (CDXC:SessionStatus 2026-10-27 in sidebar_view/view.rs).
fn approvals_below(row: &UnifiedRow) -> u16 {
    row.threads
        .iter()
        .map(|child| {
            let own = u16::from(
                child.session.row.thread_state.as_deref() != Some("done")
                    && !child.session.row.muted
                    && child.session.row.awaiting_approval,
            );
            own + approvals_below(child)
        })
        .fold(0, u16::saturating_add)
}

/// Gives the nearest drawn row above a focused session that is not drawn the active highlight.
/// `hidden` says this row itself is not drawn. Returns whether a focused session that is not drawn
/// is in this subtree and no drawn row has claimed it yet.
fn mark_active(row: &mut UnifiedRow, hidden: bool) -> bool {
    let open = row.crew.as_ref().is_some_and(|crew| crew.open);
    let mut pending = hidden && row.session.is_focused;
    for child in &mut row.threads {
        let child_hidden = hidden || !open || !child.shown;
        pending |= mark_active(child, child_hidden);
    }
    if pending && !hidden {
        if let Some(crew) = row.crew.as_mut() {
            crew.contains_active = true;
        }
        return false;
    }
    pending
}

/// Whether the focused session is `row` or under it; each coordinator on the way is told it holds it
/// below (`UnifiedCrew::active_below`).
fn mark_active_below(row: &mut UnifiedRow) -> bool {
    let mut below = false;
    for child in &mut row.threads {
        below |= mark_active_below(child);
    }
    if let Some(crew) = row.crew.as_mut() {
        crew.active_below = below;
    }
    below || row.session.is_focused
}

/// A card with a thread that needs you leaves Moving and sorts by when that thread came back.
fn lift(top: &mut UnifiedRow) {
    let mut newest: Option<i64> = None;
    let mut stack: Vec<&UnifiedRow> = top.threads.iter().collect();
    while let Some(next) = stack.pop() {
        if needs_you(&next.session.row) {
            let at = came_back_ms(&next.session.row);
            newest = Some(newest.map_or(at, |known| known.max(at)));
        }
        stack.extend(next.threads.iter());
    }
    let Some(at) = newest else {
        return;
    };
    top.came_back_ms = top.came_back_ms.max(at);
    if top.shelf == super::build::UnifiedShelf::Working {
        top.shelf = super::build::UnifiedShelf::Active;
    }
}

/// When a thread under one of `tops` stops being recent or wakes from a snooze, so the list is
/// rebuilt then; `None` when nothing in it changes with time.
pub(super) fn tree_deadline_ms(tops: &[UnifiedRow], now_ms: u64) -> Option<i64> {
    let mut next: Option<i64> = None;
    let mut keep = |at: Option<i64>| {
        if let Some(at) = at.filter(|at| *at > now_ms as i64) {
            next = Some(next.map_or(at, |known| known.min(at)));
        }
    };
    let mut stack: Vec<(&UnifiedRow, bool)> = tops.iter().map(|row| (row, false)).collect();
    while let Some((row, nested)) = stack.pop() {
        let session = &row.session.row;
        if nested {
            keep(recent_thread_deadline_ms(session));
        }
        // A snoozed worker nests again when it wakes.
        if session.coordinator_parent.is_some() {
            keep(
                session
                    .timing
                    .snoozed_until_ms
                    .filter(|at| !ghostex_gx_protocol::snooze::is_indefinite(*at)),
            );
        }
        stack.extend(row.threads.iter().map(|child| (child, true)));
    }
    next
}

/// Every row of a tree, depth first, the top one included.
pub(super) fn walk_tree<'a>(top: &'a UnifiedRow, out: &mut Vec<&'a UnifiedRow>) {
    out.push(top);
    for child in &top.threads {
        walk_tree(child, out);
    }
}

/// The keys of the coordinators above the row of `sidebar_session_id` in `top`'s tree, outermost
/// first, when the row is in it.
pub(super) fn ancestors_of(top: &UnifiedRow, sidebar_session_id: &str) -> Option<Vec<String>> {
    if top.session.row.sidebar_session_id == sidebar_session_id {
        return Some(Vec::new());
    }
    let own = top.crew.as_ref()?.key.clone();
    top.threads.iter().find_map(|child| {
        let mut chain = ancestors_of(child, sidebar_session_id)?;
        chain.insert(0, own.clone());
        Some(chain)
    })
}

/// Whether the row of `sidebar_session_id` is drawn in `top`'s tree as it is laid out now.
pub(super) fn is_drawn(top: &UnifiedRow, sidebar_session_id: &str) -> bool {
    if top.session.row.sidebar_session_id == sidebar_session_id {
        return true;
    }
    let open = top.crew.as_ref().is_some_and(|crew| crew.open);
    open && top
        .threads
        .iter()
        .any(|child| child.shown && is_drawn(child, sidebar_session_id))
}
