//! Keeps the last board until something on it changes.

use super::*;

/// Everything [`coordinator_board`] reads besides the clock, kept beside the board it built
/// (`document::AssembleCache`).
///
/// CDXC:Coordinators 2026-11-09 WHY:
/// User: "ghostex app gets slower with time until it becomes super slow". The board was projected and written out to JSON on every event of a coordinator chat, a large part of each event's document. It reads the clock only for its rows' ages, which move in whole minutes (`age_label`), so a kept board stands until the first of its rows' next minute, or until anything else it reads changes.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardInputs {
    pub(super) threads: Stamped<Option<crate::document::SharedValue>>,
    /// An ordinary session's own work (`work_source::own_work`), by its stamp.
    pub(super) own_work: Stamped<Option<Value>>,
    pub(super) needs_you: Option<Value>,
    /// What only the user may allow, and which of it is being answered: the pill's Blocked count.
    owner_asks: Option<Value>,
    owner_asks_answering: std::collections::BTreeSet<String>,
    read_ping_keys: Vec<String>,
    /// Panels stamp + only the fields `coordinator_board` reads, so unrelated panel state
    /// (`page_count_requests`, `work_dock_hidden`, `inbox_statuses`, `being_built`, etc.) never
    /// invalidates the kept board.
    panels_stamp: u64,
    board_card_toggled: std::collections::BTreeSet<String>,
    board_group_toggled: std::collections::BTreeSet<String>,
    pub(super) board_expanded: std::collections::BTreeSet<String>,
    pub(super) work_snoozed: std::collections::BTreeMap<String, crate::state::WorkSnoozeEntry>,
    work_topic_pending: Option<crate::extras::work_source::PendingTopic>,
    pub(super) board_answers: std::collections::BTreeMap<String, String>,
    pub(super) board_answer_versions: std::collections::BTreeMap<String, String>,
    pub(super) board_answer_unsent: std::collections::BTreeSet<String>,
    page_question_counts: std::collections::BTreeMap<String, (u64, u64, u64)>,
    answered_page_ids: std::collections::BTreeSet<String>,
    pending_page_submits: std::collections::BTreeMap<String, crate::state::PendingPageSubmit>,
    pub(super) board_focus: Option<(String, u64)>,
    pub(super) board_focus_group: Option<String>,
    inbox_pings_read: (
        std::collections::BTreeSet<String>,
        std::collections::BTreeSet<String>,
    ),
    inbox_dismiss_all: Option<crate::extras::inbox_dismiss_all::DismissAll>,
    command_runs: std::collections::BTreeMap<String, Value>,
    pub(super) askers: Stamped<Vec<crate::transcript::open_questions::Asker>>,
    pub(super) questions: crate::questions::forms::QuestionsInputs,
    /// The card whose notice is open: its row here carries the notice.
    stop_asking_open: Option<crate::questions::approval_why::StopNotice>,
    pub(super) resource_index: Stamped<crate::questions::resource_index::ResourceIndex>,
    queue_prompts: Stamped<Option<Vec<Value>>>,
    later_question_ids: Stamped<Vec<String>>,
    later_question_until: std::collections::BTreeMap<String, i64>,
    removed_question_ids: Stamped<Vec<String>>,
    /// The opened pages that wait only to be seen: they leave the Needs you count.
    opened_page_ids: Vec<String>,
    /// The forms and pages back from a snooze: their rows are reminders.
    reminded_question_ids: Vec<String>,
    /// Where the rows' Show in chat point (`work_cards::turns_mark`).
    pub(super) turns: (usize, String, String, Option<String>),
    pub(super) work_mode: bool,
}

pub(super) enum BoardMatch {
    Same,
    OnlyGroupToggles,
    Changed,
}

fn split_board_toggled(
    set: &std::collections::BTreeSet<String>,
) -> (
    std::collections::BTreeSet<String>,
    std::collections::BTreeSet<String>,
) {
    let mut cards = std::collections::BTreeSet::new();
    let mut groups = std::collections::BTreeSet::new();
    for entry in set {
        if entry.starts_with(CARD_KEY_PREFIX) {
            cards.insert(entry.clone());
        } else {
            groups.insert(entry.clone());
        }
    }
    (cards, groups)
}

impl BoardInputs {
    fn of(state: &ChatState, turns: &[crate::extras::work_cards::Turn]) -> Self {
        let p = &state.extras.panels;
        let (board_card_toggled, board_group_toggled) = split_board_toggled(&p.board_toggled);
        let work_mode = crate::extras::work_source::work_holder(state)
            .is_some_and(|threads| threads.get("work").is_some_and(Value::is_object));
        Self {
            turns: crate::extras::work_cards::turns_mark(turns),
            threads: state.session.coordinator_threads.clone(),
            own_work: state.session.session_work.clone(),
            needs_you: state.session.needs_you.clone(),
            owner_asks: state.session.owner_asks.clone(),
            owner_asks_answering: p.owner_asks_answering.clone(),
            read_ping_keys: state.session.read_ping_keys.clone(),
            panels_stamp: p.stamp(),
            board_card_toggled,
            board_group_toggled,
            board_expanded: p.board_expanded.clone(),
            work_snoozed: p.work_snoozed.clone(),
            work_topic_pending: p.work_topic_pending.clone(),
            board_answers: p.board_answers.clone(),
            board_answer_versions: p.board_answer_versions.clone(),
            board_answer_unsent: p.board_answer_unsent.clone(),
            page_question_counts: p.page_question_counts.clone(),
            answered_page_ids: p.answered_page_ids.clone(),
            pending_page_submits: p.pending_page_submits.clone(),
            board_focus: p.board_focus.clone(),
            board_focus_group: p.board_focus_group.clone(),
            inbox_pings_read: (p.inbox_pings.read.clone(), p.inbox_pings.unread.clone()),
            inbox_dismiss_all: p.inbox_dismiss_all.clone(),
            command_runs: p.command_runs.clone(),
            askers: state.transcript_view.askers.clone(),
            questions: crate::questions::forms::QuestionsInputs::of(&state.questions),
            stop_asking_open: state.questions.stop_asking_open.clone(),
            resource_index: state.session.resource_index.clone(),
            queue_prompts: state.session.queue_prompts.clone(),
            later_question_ids: state.session.later_question_ids.clone(),
            later_question_until: state.session.later_question_until.clone(),
            removed_question_ids: state.session.removed_question_ids.clone(),
            opened_page_ids: state.session.opened_page_ids.clone(),
            reminded_question_ids: state.session.reminded_question_ids.clone(),
            work_mode,
        }
    }

    /// By stamp where it can, by value where a stamp moved ([`Stamped::same_as`]).
    fn compare(
        &mut self,
        state: &ChatState,
        turns: &[crate::extras::work_cards::Turn],
    ) -> BoardMatch {
        // CDXC:Coordinators 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            threads,
            own_work,
            needs_you,
            owner_asks,
            owner_asks_answering,
            read_ping_keys,
            panels_stamp,
            board_card_toggled,
            board_group_toggled,
            board_expanded,
            work_snoozed,
            work_topic_pending,
            board_answers,
            board_answer_versions,
            board_answer_unsent,
            page_question_counts,
            answered_page_ids,
            pending_page_submits,
            board_focus,
            board_focus_group,
            inbox_pings_read,
            inbox_dismiss_all,
            command_runs,
            askers,
            questions,
            resource_index,
            queue_prompts,
            later_question_ids,
            later_question_until,
            removed_question_ids,
            opened_page_ids,
            stop_asking_open,
            reminded_question_ids,
            turns: mark,
            work_mode,
        } = self;
        let _ = work_mode;
        let base_same = *mark == crate::extras::work_cards::turns_mark(turns)
            && threads.same_as(&state.session.coordinator_threads)
            && own_work.same_as(&state.session.session_work)
            && *needs_you == state.session.needs_you
            && *owner_asks == state.session.owner_asks
            && *read_ping_keys == state.session.read_ping_keys
            && askers.same_as(&state.transcript_view.askers)
            && questions.matches(&state.questions)
            && resource_index.same_as(&state.session.resource_index)
            && queue_prompts.same_as(&state.session.queue_prompts)
            && later_question_ids.same_as(&state.session.later_question_ids)
            && *later_question_until == state.session.later_question_until
            && removed_question_ids.same_as(&state.session.removed_question_ids)
            && *stop_asking_open == state.questions.stop_asking_open
            && *opened_page_ids == state.session.opened_page_ids
            && *reminded_question_ids == state.session.reminded_question_ids;
        if !base_same {
            return BoardMatch::Changed;
        }
        let p = &state.extras.panels;
        let p_now = p.stamp();
        if *panels_stamp == p_now {
            return BoardMatch::Same;
        }
        if *work_snoozed != p.work_snoozed
            || *work_topic_pending != p.work_topic_pending
            || *owner_asks_answering != p.owner_asks_answering
            || *board_answers != p.board_answers
            || *board_answer_versions != p.board_answer_versions
            || *board_answer_unsent != p.board_answer_unsent
            || *page_question_counts != p.page_question_counts
            || *answered_page_ids != p.answered_page_ids
            || *pending_page_submits != p.pending_page_submits
            || *board_focus != p.board_focus
            || *board_focus_group != p.board_focus_group
            || inbox_pings_read.0 != p.inbox_pings.read
            || inbox_pings_read.1 != p.inbox_pings.unread
            || *inbox_dismiss_all != p.inbox_dismiss_all
            || *command_runs != p.command_runs
        {
            return BoardMatch::Changed;
        }
        let (cards_now, groups_now) = split_board_toggled(&p.board_toggled);
        if *board_card_toggled != cards_now {
            return BoardMatch::Changed;
        }
        let group_toggles_moved =
            *board_group_toggled != groups_now || *board_expanded != p.board_expanded;
        *panels_stamp = p_now;
        if group_toggles_moved {
            *board_group_toggled = groups_now;
            *board_expanded = p.board_expanded.clone();
            BoardMatch::OnlyGroupToggles
        } else {
            BoardMatch::Same
        }
    }
}

/// Applies only group fold/expand toggles (`board_toggled`, `board_expanded`) directly to an
/// already-built board JSON value using each group's `columnRows`.
fn patch_board_group_toggles(board: &Value, state: &ChatState, work_mode: bool) -> Value {
    if !board.is_object() {
        return board.clone();
    }
    let mut next = board.clone();
    let panels = &state.extras.panels;
    if next["agentFold"].is_object() {
        next["agentFold"]["open"] = json!(panels
            .board_toggled
            .contains(crate::extras::work_panel::AGENT_FOLD));
    }
    if let Some(groups) = next["groups"].as_array_mut() {
        for group in groups {
            let id = text(group, "id").to_string();
            let folded = if work_mode {
                crate::extras::work_panel::folded_by_default(&id)
            } else {
                folded_by_default(&id)
            };
            let open = folded == panels.board_toggled.contains(&id);
            let expanded = panels.board_expanded.contains(&id);
            let total = group["count"].as_u64().unwrap_or(0) as usize;
            let all_rows = group["columnRows"].as_array().cloned().unwrap_or_default();
            let not_shown = total.saturating_sub(all_rows.len());
            let more_label = if all_rows.len() <= GROUP_ROWS {
                String::new()
            } else if expanded {
                "Show fewer".to_string()
            } else {
                format!("{} more", all_rows.len() - GROUP_ROWS)
            };
            let rows = if open {
                if expanded {
                    all_rows
                } else {
                    all_rows.into_iter().take(GROUP_ROWS).collect()
                }
            } else {
                Vec::new()
            };
            group["open"] = json!(open);
            group["rows"] = Value::Array(rows);
            group["moreLabel"] = json!(if open { more_label } else { String::new() });
            group["notShown"] = json!(if open && expanded { not_shown } else { 0 });
        }
    }
    next
}

/// A kept board: its inputs, the clock it was built at, the moment its first age label changes,
/// and the value.
pub type KeptBoard = (BoardInputs, i64, Option<i64>, crate::document::SharedValue);

/// When the board next reads differently with nothing but the clock moving: the first age label on
/// it to change (`age_label_changes_at`, over every row the board can show), or the first snooze
/// to end, which moves its ask back under Needs you.
///
/// CDXC:SessionChat 2026-11-11 WHY:
/// It was the next whole minute since ANY item's time. A coordinator with 231 items has one of
/// those about every quarter of a second, so the kept board never stood and every event of the
/// chat built the whole panel again (`work_cards/turns.rs` `turns`). An age reads in minutes for an
/// hour, then in hours, then in days, so most rows change hourly or daily.
pub(super) fn ages_change_at(state: &ChatState, now_ms: i64) -> Option<i64> {
    let next = |at: i64| crate::transcript::message_time::age_label_changes_at(now_ms, at);
    let board_rows = state
        .session
        .coordinator_threads
        .as_deref()
        .and_then(|threads| threads.get("board"))
        .and_then(|board| board.get("groups"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|group| group.get("rows").and_then(Value::as_array))
        .flatten()
        .filter_map(|row| at_ms(text(row, "at")));
    let work = crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|item| {
            std::iter::once(text(item, "at")).chain(
                item["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|ask| text(ask, "askedAt")),
            )
        })
        .filter_map(at_ms);
    let board_rows = board_rows.chain(work);
    let questions = crate::questions::open_questions::all_unanswered_at(state, now_ms)
        .into_iter()
        .filter_map(|asker| asker.at);
    board_rows
        .chain(questions)
        .map(next)
        .chain(crate::extras::work_cards::snoozes_end_at(state, now_ms))
        .chain(crate::extras::work_cards::reset_countdown_changes_at(
            state, now_ms,
        ))
        .min()
}

/// [`project`], reused while its inputs are the ones `kept` was built from and no age on it moved.
pub fn project_kept(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptBoard>,
    turns: &[crate::extras::work_cards::Turn],
) -> crate::document::SharedValue {
    project_kept_with_dock(state, context, kept, turns, None)
}

/// [`project_kept`], reusing an already-built `workDock` (`document::assemble`).
pub fn project_kept_with_dock(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptBoard>,
    turns: &[crate::extras::work_cards::Turn],
    dock: Option<&Value>,
) -> crate::document::SharedValue {
    let now_ms = context.now_millis();
    if let Some((inputs, built_at, changes_at, board)) = kept.as_mut() {
        if now_ms >= *built_at && changes_at.is_none_or(|at| now_ms < at) {
            match inputs.compare(state, turns) {
                BoardMatch::Same => return board.clone(),
                BoardMatch::OnlyGroupToggles => {
                    let patched = crate::document::SharedValue::from(patch_board_group_toggles(
                        board,
                        state,
                        inputs.work_mode,
                    ));
                    *board = patched.clone();
                    return patched;
                }
                BoardMatch::Changed => {}
            }
        }
    }
    let board = crate::document::SharedValue::from(
        coordinator_board_with_dock(state, context, turns, dock)
            .and_then(|board| serde_json::to_value(board).ok())
            .unwrap_or(Value::Null),
    );
    *kept = Some((
        BoardInputs::of(state, turns),
        now_ms,
        ages_change_at(state, now_ms),
        board.clone(),
    ));
    board
}

/// A Needs you count in words that agree with it: "1 needs you", "2 need you".
///
/// CDXC:Coordinators 2026-11-11 DECISION:
/// User, of the dock header's "1 need you": it should say "needs you". Every place that writes
/// this count (the Work pill, the Work panel's header, the dock's header and its "N more" line)
/// agrees with its number. Supersedes "need you" for any number.
pub fn needs_you(count: usize) -> String {
    crate::extras::work_panel::asks_count_label(count)
}

/// The document value, `null` when there is no board.
pub fn project(state: &ChatState, context: &ChatContext) -> Value {
    coordinator_board(state, context)
        .and_then(|board| serde_json::to_value(board).ok())
        .unwrap_or(Value::Null)
}
