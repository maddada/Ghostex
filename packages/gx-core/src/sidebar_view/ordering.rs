//! The display order of a group's rows, and which section heading each row sits under.
//!
//! CDXC:Drafts 2026-11-02 DECISION:
//! User: "please for all empty sessions / draft sessions move those to the draft area and always expand that when a new session goes there (i know draft was supposed to be for sessions that have content that were left, but i want new sessions even if empty, to go there from now on)". Every session nobody has sent a message to yet (gxserver's draft marker), empty or holding unsent text, sits in the DRAFTS section below Pinned and above Sessions from the moment it is created, and leaves it for its usual place once its first message is sent or the agent starts working. A session arriving in Drafts opens the heading (gx_store/draft_arrivals.rs). This supersedes the 2026-09-15 decision that kept new sessions at the top of Sessions for 10 minutes and moved only drafts holding text into Drafts.
//! User (2026-09-15, still in force): pinning a draft moves it into Pinned, retaining its unsent text.
//!
//! Ported from `active-sessions-sort.ts`, `session-drafts.ts` and `session-snooze.ts` in
//! packages/shared and `sidebar-app/project-session-section-model.ts` in packages/core-ui (all
//! deleted 2026-10-01; see git history).
//!
//! SEE-ALSO: apps/mobile/app/src/contract/grouping.ts mirrors the parked ordering.

use std::collections::{HashMap, HashSet};

use super::inputs::{ProjectSessionOrder, SectionId, SessionSortMode};
use super::view::{SessionRow, SessionView};

/// A new session leads the list for ten minutes.
pub(crate) const NEW_SESSION_PRIORITY_MS: i64 = 10 * 60 * 1_000;

/// `isNewSidebarSession`.
pub(crate) fn is_new_session(row: &SessionRow, now_ms: u64) -> bool {
    row.timing
        .created_ms
        .is_some_and(|created| created + NEW_SESSION_PRIORITY_MS > now_ms as i64)
}

/// `isSidebarSessionSnoozed`, on the parsed wake time alone.
///
/// CDXC:Sessions 2026-09-20 WHY:
/// One function, because three things have to agree about the exact moment a snooze ends: the
/// section a row is drawn in, whether its menu offers Snooze or Unsnooze, and (M5) the action
/// surface. A second copy of `wake_at > now` in the menu builder was the shape that lets the two
/// drift by a tick, which would draw a row in the Snoozed section whose menu already offers the
/// presets. The boundary is strictly greater: gxserver keeps `snoozedUntil` on the row until its
/// own sweep clears it, so a wake time in the past must never hide a session.
pub fn session_is_snoozed(snoozed_until_ms: Option<i64>, now_ms: u64) -> bool {
    snoozed_until_ms.is_some_and(|wake_at| wake_at > now_ms as i64)
}

/// `isSidebarSessionSnoozed` for a drawn row.
pub(crate) fn is_snoozed(row: &SessionRow, now_ms: u64) -> bool {
    session_is_snoozed(row.timing.snoozed_until_ms, now_ms)
}

/// `isSidebarDraftSectionSession`: a never-sent session that is not pinned (CDXC:Drafts 2026-11-02
/// above).
pub(crate) fn is_draft_section_session(row: &SessionRow) -> bool {
    row.is_draft && !row.is_pinned
}

/// Whether a row sits in its project's Working section while Group working sessions is on: its
/// agent is working, and nothing on it is waiting for the user (an unanswered question's pink fill,
/// or a failed model change's red dot). A working row never has the blue attention dot. The rows
/// [`held_out_of_working`] names stay where they are whatever this says.
///
/// CDXC:Sidebar 2026-10-05 DECISION:
/// User: "Add a setting that hides sessions that are working status (should be in filter & view and also in settings, both toggle same thing)", then, replacing hiding: "For the hide working we should have a new section called working in the sidebar and minimize it by default basically unless it has pink or blue dot or it's not working anymore then it goes back to sessions section under the project". One setting, `groupWorkingSessions` (off by default), toggled from the More menu's Sort & Filter page and from Settings > Sidebar. Each project gets a Working heading between Drafts and Sessions, collapsed by default (and, like Drafts, Parked and Snoozed, collapsed again after a restart). Only rows that would otherwise sit in Sessions move there; pinned, draft, parked and snoozed rows keep their own headings. A row returns to Sessions on its own the moment it stops working or starts waiting on the user. The session you have open stays in Sessions while its agent works (decided after a live test showed the focused coordinator folding away into the collapsed heading), and so does every coordinator above it, so opening a thread never hides it inside its working coordinator's block.
pub(crate) fn is_grouped_working(row: &SessionRow) -> bool {
    !row.is_browser
        && row.activity == "working"
        && !row.has_question()
        && !row.awaiting_approval
        && !row.model_selection_failed
        && !row.program_status_failed
}

/// The rows Group working sessions leaves in their own section even while their agent works, by
/// sidebar row id: the focused session and the coordinators above it in this group
/// (CDXC:Sidebar 2026-10-05 on [`is_grouped_working`]). Empty when nothing in the group is focused.
pub(crate) fn held_out_of_working(sessions: &[SessionView]) -> HashSet<String> {
    let mut held = HashSet::new();
    let Some(focused) = sessions.iter().position(|session| session.is_focused) else {
        return held;
    };
    let by_key: HashMap<_, usize> = sessions
        .iter()
        .enumerate()
        .filter_map(|(index, session)| session.row.key.as_ref().map(|key| (key, index)))
        .collect();
    let mut index = focused;
    // Bounded by the group's size, so a coordinator cycle cannot loop.
    for _ in 0..sessions.len() {
        let row = &sessions[index].row;
        if !held.insert(row.sidebar_session_id.clone()) {
            break;
        }
        match row
            .coordinator_parent
            .as_ref()
            .and_then(|parent| by_key.get(parent))
        {
            Some(parent) => index = *parent,
            None => break,
        }
    }
    held
}

/// Whether a row sits in its project's Terminals section: a terminal with no agent in it. One an
/// agent was started in reads as that agent's chat (it has its icon) and sits in Sessions.
///
/// CDXC:Sidebar 2026-12-29 DECISION:
/// User, of the terminals agents open: "we need those as a new section called terminals should be below sessions section in the sidebar". Every plain terminal of a project sits there, whoever opened it. Pinned, parked and snoozed ones keep their own headings.
/// SEE-ALSO: apps/mobile/app/src/contract/grouping.ts `sessionKindSection`.
pub(crate) fn is_plain_terminal(row: &SessionRow) -> bool {
    row.is_plain_terminal
}

/// `getProjectSessionSection`, plus the Working and Terminals headings. `group_working` is false for a row
/// [`held_out_of_working`] names.
pub(crate) fn section_of(
    row: &SessionRow,
    enable_parking: bool,
    group_working: bool,
    now_ms: u64,
) -> SectionId {
    if row.is_browser {
        return SectionId::Browser;
    }
    // Ghostex AI's one row never folds away on a shelf, also when an older version put it there.
    if row.is_chief {
        return SectionId::Pinned;
    }
    if is_snoozed(row, now_ms) {
        return SectionId::Snoozed;
    }
    if enable_parking && row.is_parked {
        return SectionId::Parked;
    }
    if row.is_autopilot_supervisor {
        return SectionId::Autopilot;
    }
    if is_draft_section_session(row) {
        return SectionId::Drafts;
    }
    if row.is_pinned {
        SectionId::Pinned
    } else if is_plain_terminal(row) {
        SectionId::Terminals
    } else if group_working && is_grouped_working(row) {
        SectionId::Working
    } else {
        SectionId::Sessions
    }
}

/// The next moment a row's section or order changes on its own.
pub(crate) fn row_deadline_ms(row: &SessionRow, now_ms: u64) -> Option<u64> {
    let now = now_ms as i64;
    [
        row.timing
            .created_ms
            .map(|created| created + NEW_SESSION_PRIORITY_MS),
        row.timing
            .snoozed_until_ms
            .filter(|wake_at| !ghostex_gx_protocol::snooze::is_indefinite(*wake_at)),
        super::threads::recent_thread_deadline_ms(row),
    ]
    .into_iter()
    .flatten()
    .filter(|deadline| *deadline > now)
    .map(|deadline| deadline as u64)
    .min()
}

/// `createDisplaySessionLayout` for one group: browser rows first, then terminal rows, each split
/// into pinned, drafts, working (while `group_working` is on, except the `held` rows), new, the
/// rest, plain terminals, parked, and snoozed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn order_rows_for_display(
    rows: &[std::sync::Arc<SessionRow>],
    sort_mode: SessionSortMode,
    session_order: ProjectSessionOrder,
    pinned_order: super::inputs::PinnedSessionOrder,
    enable_parking: bool,
    group_working: bool,
    held: &HashSet<String>,
    saved_order: bool,
    now_ms: u64,
) -> Vec<usize> {
    let mut browser: Vec<usize> = Vec::new();
    let mut terminal: Vec<usize> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if row.is_browser {
            browser.push(index);
        } else {
            terminal.push(index);
        }
    }
    let sort_by_last_activity = sort_mode == SessionSortMode::LastActivity;
    let mut ordered = order_kind(
        rows,
        &browser,
        sort_by_last_activity,
        session_order,
        pinned_order,
        enable_parking,
        group_working,
        held,
        saved_order,
        now_ms,
    );
    ordered.extend(order_kind(
        rows,
        &terminal,
        sort_by_last_activity,
        session_order,
        pinned_order,
        enable_parking,
        group_working,
        held,
        saved_order,
        now_ms,
    ));
    ordered
}

#[allow(clippy::too_many_arguments)]
fn order_kind(
    rows: &[std::sync::Arc<SessionRow>],
    indices: &[usize],
    sort_by_last_activity: bool,
    session_order: ProjectSessionOrder,
    pinned_order: super::inputs::PinnedSessionOrder,
    enable_parking: bool,
    group_working: bool,
    held: &HashSet<String>,
    saved_order: bool,
    now_ms: u64,
) -> Vec<usize> {
    let manual = session_order == ProjectSessionOrder::Manual;
    let mut pinned: Vec<usize> = Vec::new();
    let mut autopilot: Vec<usize> = Vec::new();
    let mut drafts: Vec<usize> = Vec::new();
    let mut working: Vec<usize> = Vec::new();
    let mut new_sessions: Vec<usize> = Vec::new();
    let mut other: Vec<usize> = Vec::new();
    let mut terminals: Vec<usize> = Vec::new();
    let mut parked: Vec<usize> = Vec::new();
    let mut snoozed: Vec<usize> = Vec::new();
    for index in indices {
        let row = &rows[*index];
        if row.is_chief {
            pinned.push(*index);
        } else if is_snoozed(row, now_ms) {
            snoozed.push(*index);
        } else if enable_parking && row.is_parked {
            parked.push(*index);
        } else if !row.is_browser && row.is_autopilot_supervisor {
            autopilot.push(*index);
        } else if !row.is_browser && is_draft_section_session(row) {
            drafts.push(*index);
        } else if row.is_pinned {
            pinned.push(*index);
        } else if is_plain_terminal(row) {
            terminals.push(*index);
        } else if group_working
            && is_grouped_working(row)
            && !held.contains(&row.sidebar_session_id)
        {
            working.push(*index);
        } else if session_order == ProjectSessionOrder::Recent
            && !row.is_browser
            && is_new_session(row, now_ms)
        {
            new_sessions.push(*index);
        } else {
            other.push(*index);
        }
    }
    // Newest first by creation time; an unparsable time reads as 0, and equal times keep the
    // existing order.
    let created = |index: &usize| rows[*index].timing.created_ms.unwrap_or(0);
    let by_created_desc = |left: &usize, right: &usize| created(right).cmp(&created(left));
    drafts.sort_by(by_created_desc);
    new_sessions.sort_by(by_created_desc);
    sort_pinned(rows, &mut pinned, pinned_order);
    sort_autopilot(rows, &mut autopilot);
    // CDXC:Sidebar 2026-12-05 DECISION:
    // User (Q473, "yes, as built" with the review's bugs fixed; Q474 both places): Settings > Sessions' Session order (`projectSessionOrder`, also in Sort & Filter) orders the Project sidebar's Working and Sessions by Recent activity (`sort_by_activity`, the default), Alphabetical, Created (newest first) or Manual (the dragged `sidebarOrder`, a new session first). Only Recent activity keeps the 10-minute New bucket: under Alphabetical and Created a new session takes its place in that order at once, and Manual never moves a row on its own. Pinned, Drafts, Autopilot, Parked and Snoozed keep their own order. Supersedes the 2026-12-03 WHY.
    // SEE-ALSO: unified_sidebar/build.rs `unified_session_cmp` (same title comparison).
    if sort_by_last_activity || manual {
        for section in [&mut working, &mut other, &mut terminals] {
            match session_order {
                ProjectSessionOrder::Recent => sort_by_activity(rows, section),
                ProjectSessionOrder::Alphabetical => section.sort_by(|left, right| {
                    let title = |index: &usize| rows[*index].display_title.to_lowercase();
                    title(left).cmp(&title(right)).then_with(|| {
                        rows[*left]
                            .sidebar_session_id
                            .cmp(&rows[*right].sidebar_session_id)
                    })
                }),
                ProjectSessionOrder::Created => section.sort_by(by_created_desc),
                // Rows of a session group arrive in its own saved order, which a drop in it
                // writes; only a project's rows follow `sidebarOrder`.
                ProjectSessionOrder::Manual if saved_order => section.sort_by(|left, right| {
                    let at = |index: &usize| {
                        let timing = &rows[*index].timing;
                        timing
                            .sidebar_order_at_ms
                            .or(timing.created_ms)
                            .unwrap_or(0)
                    };
                    manual_session_cmp(
                        (
                            rows[*left].sidebar_order,
                            at(left),
                            &rows[*left].sidebar_session_id,
                        ),
                        (
                            rows[*right].sidebar_order,
                            at(right),
                            &rows[*right].sidebar_session_id,
                        ),
                    )
                }),
                ProjectSessionOrder::Manual => {}
            }
        }
    }
    sort_parked_by_last_activity(rows, &mut parked);

    let mut ordered = pinned;
    ordered.extend(autopilot);
    ordered.extend(drafts);
    ordered.extend(working);
    ordered.extend(new_sessions);
    ordered.extend(other);
    ordered.extend(terminals);
    ordered.extend(parked);
    ordered.extend(snoozed);
    ordered
}

/// Manual order: `sidebarOrder` ascending with a missing or 0 first (a new session leads until it is
/// moved), then newest first by [`manual_order_ms`], then the id. The drag's membership list sorts by the same key
/// (`sidebar_drag/inventory.rs`), so a drop writes the order the list shows.
pub(crate) fn manual_session_cmp(
    left: (Option<i64>, i64, &str),
    right: (Option<i64>, i64, &str),
) -> std::cmp::Ordering {
    left.0
        .unwrap_or(0)
        .cmp(&right.0.unwrap_or(0))
        .then(right.1.cmp(&left.1))
        .then(left.2.cmp(right.2))
}

/// When a row took its place among the rows at the same `sidebarOrder`: the moment gxserver lifted it
/// to the top on its first message (`sidebarOrderAt`, CDXC:Sidebar 2026-12-22 in
/// server/src/domain/repository/session_manual_order.rs), else when it was created; 0 when neither
/// reads.
pub(crate) fn manual_order_ms(sidebar_order_at: Option<&str>, created_at: &str) -> i64 {
    sidebar_order_at
        .and_then(super::text::parse_iso_ms)
        .or_else(|| super::text::parse_iso_ms(created_at))
        .unwrap_or(0)
}

/// Autopilot supervisors in Main Hub: this computer's first, then the other computers' newest
/// active first.
fn sort_autopilot(rows: &[std::sync::Arc<SessionRow>], autopilot: &mut [usize]) {
    autopilot.sort_by(|left, right| {
        let is_local = |index: &usize| {
            rows[*index]
                .key
                .as_ref()
                .is_some_and(|key| key.machine.is_local())
        };
        let time = |index: &usize| rows[*index].timing.last_interaction_ms.unwrap_or(0);
        is_local(right)
            .cmp(&is_local(left))
            .then_with(|| time(right).cmp(&time(left)))
            .then_with(|| {
                rows[*left]
                    .sidebar_session_id
                    .cmp(&rows[*right].sidebar_session_id)
            })
    });
}

/// The Pinned section's order (CDXC:Sidebar 2026-11-07 DECISION in inputs.rs, Pinned order).
///
/// CDXC:Sidebar 2026-11-07 WHY:
/// Manual keeps gxserver's `sidebarOrder` across every row the section draws. A project's rows
/// already arrive in that order, but a Pinned section can mix rows of several projects: another
/// computer's copy of the project in the one list (merged.rs) and a worktree's sessions folded
/// into their parent (worktree_fold.rs) arrive after the project's own. Sorting them by the one
/// number lets a drag place any pinned row before or after any other (sidebar_drag/
/// session_drop.rs `plan_drawn_pinned_move`, which numbers them); before, those rows were
/// stuck after the project's own and a drag that involved them did nothing. A row with no saved
/// order follows the numbered ones in the order it came in (the sort is stable).
fn sort_pinned(
    rows: &[std::sync::Arc<SessionRow>],
    pinned: &mut [usize],
    pinned_order: super::inputs::PinnedSessionOrder,
) {
    sort_pinned_by_rule(rows, pinned, pinned_order);
    // CDXC:Chief 2026-11-08 DECISION:
    // User: "always pin 1 thread to the top of Main Hub called Chief of Staff ... and can have multiple chiefs of staff from different machines in 1 place". The Chief of Staff rows lead the Pinned group whatever its order rule: this computer's first, then the other computers' (merged.rs adds theirs to the one home list).
    pinned.sort_by_key(|index| {
        let row = &rows[*index];
        match (
            row.is_chief,
            row.key.as_ref().is_some_and(|key| key.machine.is_local()),
        ) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        }
    });
}

fn sort_pinned_by_rule(
    rows: &[std::sync::Arc<SessionRow>],
    pinned: &mut [usize],
    pinned_order: super::inputs::PinnedSessionOrder,
) {
    match pinned_order {
        super::inputs::PinnedSessionOrder::Manual => {
            pinned.sort_by_key(|index| rows[*index].sidebar_order.unwrap_or(i64::MAX));
        }
        super::inputs::PinnedSessionOrder::Recent => {
            pinned.sort_by(|left, right| {
                let came_back = |index: &usize| crate::unified_sidebar::came_back_ms(&rows[*index]);
                came_back(right).cmp(&came_back(left)).then_with(|| {
                    rows[*left]
                        .sidebar_session_id
                        .cmp(&rows[*right].sidebar_session_id)
                })
            });
        }
    }
}

/// `getSessionActivitySortPriority`.
fn activity_priority(row: &SessionRow) -> u8 {
    match row.activity.as_str() {
        "attention" => 2,
        "working" if is_meaningful_working_stint(row) => 1,
        _ => 0,
    }
}

/// `isMeaningfulWorkingStint`: a working row earns its priority once the activity clock has caught
/// up with the current stint. A row without both stamps keeps the priority at once.
fn is_meaningful_working_stint(row: &SessionRow) -> bool {
    match (
        row.timing.working_started_ms,
        row.timing.last_interaction_ms,
    ) {
        (Some(started), Some(recency)) => recency >= started,
        // A row without both stamps, or with one that does not parse, keeps the legacy priority.
        _ => true,
    }
}

/// `getSessionActivitySortTime`.
fn activity_sort_time(row: &SessionRow, priority: u8) -> i64 {
    if priority == 1 {
        if let Some(started) = row.timing.working_started_ms {
            return started;
        }
    }
    row.timing.last_interaction_ms.unwrap_or(0)
}

/// `sortSessionIdsByLastActivity`: attention first, then a meaningful working stint, then recency,
/// with the existing order as the tie-break.
fn sort_by_activity(rows: &[std::sync::Arc<SessionRow>], indices: &mut [usize]) {
    let mut keyed: Vec<(u8, i64, usize, usize)> = indices
        .iter()
        .enumerate()
        .map(|(position, index)| {
            let row = &rows[*index];
            let priority = activity_priority(row);
            (
                priority,
                activity_sort_time(row, priority),
                position,
                *index,
            )
        })
        .collect();
    keyed.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(right.1.cmp(&left.1))
            .then(left.2.cmp(&right.2))
    });
    for (slot, entry) in keyed.into_iter().enumerate() {
        indices[slot] = entry.3;
    }
}

/// `sortParkedSessionIdsByLastActivity`: latest active first, ties by sidebar session id.
///
/// CDXC:Sessions 2026-09-12 DECISION:
/// User: every sidebar and session list on GPUI, mobile and web shows parked sessions from latest active to oldest, regardless of the active-session sort mode.
/// Parked rows use the activity timestamp alone, without attention or working priority.
///
/// CDXC:StateSync 2026-09-20 SEE-ALSO:
/// packages/shared/active-sessions-sort.ts (deleted 2026-10-01) broke the tie with `localeCompare`; see the note in projects.rs on why byte order was the same order in the desktop's QuickJS and is not in V8.
fn sort_parked_by_last_activity(rows: &[std::sync::Arc<SessionRow>], indices: &mut [usize]) {
    indices.sort_by(|left, right| {
        let time = |index: &usize| rows[*index].timing.last_interaction_ms.unwrap_or(0);
        time(right).cmp(&time(left)).then_with(|| {
            rows[*left]
                .sidebar_session_id
                .cmp(&rows[*right].sidebar_session_id)
        })
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::sidebar_view::PinnedSessionOrder;

    const NOW: u64 = 10_000_000;

    fn row(
        id: &str,
        title: &str,
        created: i64,
        interaction: i64,
        activity: &str,
    ) -> Arc<SessionRow> {
        let mut row = SessionRow {
            sidebar_session_id: id.to_string(),
            display_title: title.to_string(),
            activity: activity.to_string(),
            ..SessionRow::default()
        };
        row.timing.created_ms = Some(created);
        row.timing.last_interaction_ms = Some(interaction);
        Arc::new(row)
    }

    /// The Sessions section's order under `order`, for three rows whose orders all differ.
    fn ordered(order: ProjectSessionOrder, mode: SessionSortMode) -> Vec<String> {
        let rows = vec![
            row("a", "beta", 200, 900, "idle"),
            row("b", "Alpha", 100, 100, "idle"),
            row("c", "alpha", 150, 50, "attention"),
        ];
        order_rows_for_display(
            &rows,
            mode,
            order,
            PinnedSessionOrder::Manual,
            false,
            false,
            &HashSet::new(),
            true,
            NOW,
        )
        .into_iter()
        .map(|index| rows[index].sidebar_session_id.clone())
        .collect()
    }

    /// Rows as (id, created ms, `sidebarOrder`), all idle, in Sessions order under `order`.
    fn by_saved_order(
        order: ProjectSessionOrder,
        specs: &[(&str, i64, Option<i64>)],
    ) -> Vec<String> {
        let rows: Vec<Arc<SessionRow>> = specs
            .iter()
            .map(|(id, created, saved)| {
                let mut row = (*row(id, id, *created, 0, "attention")).clone();
                row.sidebar_order = *saved;
                Arc::new(row)
            })
            .collect();
        order_rows_for_display(
            &rows,
            SessionSortMode::LastActivity,
            order,
            PinnedSessionOrder::Manual,
            false,
            false,
            &HashSet::new(),
            true,
            NOW,
        )
        .into_iter()
        .map(|index| rows[index].sidebar_session_id.clone())
        .collect()
    }

    #[test]
    fn plain_terminals_follow_sessions_under_their_own_heading() {
        let terminal = |id: &str| {
            let mut row = (*row(id, id, 0, 900, "working")).clone();
            row.is_plain_terminal = true;
            row
        };
        // A working terminal stays put while Group working sessions is on.
        assert_eq!(
            section_of(&terminal("t"), true, true, NOW),
            SectionId::Terminals
        );
        let mut pinned = terminal("pinned");
        pinned.is_pinned = true;
        assert_eq!(section_of(&pinned, true, true, NOW), SectionId::Pinned);
        let mut parked = terminal("parked");
        parked.is_parked = true;
        assert_eq!(section_of(&parked, true, true, NOW), SectionId::Parked);

        let rows = vec![
            Arc::new(parked),
            Arc::new(terminal("t")),
            row("chat", "chat", 0, 100, "idle"),
            Arc::new(pinned),
        ];
        let order: Vec<&str> = order_rows_for_display(
            &rows,
            SessionSortMode::LastActivity,
            ProjectSessionOrder::Recent,
            PinnedSessionOrder::Manual,
            true,
            true,
            &HashSet::new(),
            true,
            NOW,
        )
        .into_iter()
        .map(|index| rows[index].sidebar_session_id.as_str())
        .collect();
        assert_eq!(order, ["pinned", "chat", "t", "parked"]);
    }

    #[test]
    fn manual_orders_by_saved_order_with_unsaved_first_then_newest() {
        let specs = [
            ("a", 100, Some(2000)),
            ("b", 200, Some(1000)),
            ("c", 300, None),
            ("d", 400, Some(0)),
        ];
        // d and c have no saved place: newest first, ahead of every saved row.
        let order = by_saved_order(ProjectSessionOrder::Manual, &specs);
        assert_eq!(order, ["d", "c", "b", "a"]);
    }

    #[test]
    fn manual_keeps_a_young_session_in_sessions_where_recent_lifts_it() {
        // Created a minute before NOW: Recent lifts it into the New bucket above the older
        // attention row; Manual leaves it where its saved order puts it.
        let specs = [
            ("old", 0, Some(1000)),
            ("young", NOW as i64 - 60_000, Some(2000)),
        ];
        assert_eq!(
            by_saved_order(ProjectSessionOrder::Recent, &specs),
            ["young", "old"]
        );
        assert_eq!(
            by_saved_order(ProjectSessionOrder::Manual, &specs),
            ["old", "young"]
        );
    }

    #[test]
    fn recent_puts_attention_first_then_the_last_interaction() {
        let order = ordered(ProjectSessionOrder::Recent, SessionSortMode::LastActivity);
        assert_eq!(order, ["c", "a", "b"]);
    }

    #[test]
    fn created_is_newest_first_whatever_needs_attention() {
        let order = ordered(ProjectSessionOrder::Created, SessionSortMode::LastActivity);
        assert_eq!(order, ["a", "c", "b"]);
    }

    #[test]
    fn alphabetical_ignores_case_and_breaks_ties_by_id() {
        let order = ordered(
            ProjectSessionOrder::Alphabetical,
            SessionSortMode::LastActivity,
        );
        assert_eq!(order, ["b", "c", "a"]);
    }

    #[test]
    fn manual_sort_mode_sorts_nothing_whatever_the_order() {
        let order = ordered(ProjectSessionOrder::Alphabetical, SessionSortMode::Manual);
        assert_eq!(order, ["a", "b", "c"]);
    }

    #[test]
    fn manual_session_order_reads_as_manual_sort_mode_so_a_drag_is_allowed() {
        // `plan_session_move` refuses an in-group drag of an unpinned row unless the mode is Manual.
        let read = |value: &str| {
            crate::sidebar_view::SidebarSettings::from_settings_json(
                &serde_json::json!({ "projectSessionOrder": value }),
                SessionSortMode::LastActivity,
            )
            .sort_mode
        };
        assert_eq!(read("manual"), SessionSortMode::Manual);
        assert_eq!(read("created"), SessionSortMode::LastActivity);
    }
}
