use super::*;

/// Everything [`project`] reads besides the clock, kept beside the cards it built
/// (`document::AssembleCache`), so an event that moves nothing here (a streamed token of a reply
/// that already has words) does not walk the transcript again.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkInputs {
    /// The stamp of the coordinator threads `work` was read from, and those threads themselves
    /// (shared, `document::SharedValue`), which hold the `work` the cards were built from.
    threads: u64,
    held_threads: Option<crate::document::SharedValue>,
    /// An ordinary session's own work (`work_source::own_work`), by its stamp.
    own_work: crate::state::Stamped<Option<Value>>,
    messages: usize,
    last_id: String,
    last_has_words: bool,
    /// The stamp of the panels `answers` was read from.
    panels: u64,
    answers: BTreeMap<String, String>,
    answer_versions: BTreeMap<String, String>,
    /// The newest turn's line rides on "Worked for" while that shows (`merged_turn`).
    worked: bool,
    /// Snoozes sent from here (`snoozed`).
    snoozed: BTreeMap<String, crate::state::WorkSnoozeEntry>,
}

/// Whether the chat's last message is a reply with words in it.
fn last_has_words(state: &ChatState) -> bool {
    state.messages.composed.last().is_some_and(|message| {
        message.role == ChatRole::Assistant && crate::transcript::prose::has_prose(&message.blocks)
    })
}

/// Whether the newest turn's line rides on "Worked for" (`merged_turn`).
fn worked(state: &ChatState) -> bool {
    state.transcript_view.worked_line.is_some()
}

impl WorkInputs {
    fn of(state: &ChatState) -> Self {
        let last = state.messages.composed.last();
        Self {
            threads: state.session.coordinator_threads.stamp(),
            held_threads: (*state.session.coordinator_threads).clone(),
            own_work: state.session.session_work.clone(),
            messages: state.messages.composed.len(),
            last_id: last.map(|message| message.id.clone()).unwrap_or_default(),
            last_has_words: last_has_words(state),
            panels: state.extras.panels.stamp(),
            answers: state.extras.panels.board_answers.clone(),
            answer_versions: state.extras.panels.board_answer_versions.clone(),
            worked: worked(state),
            snoozed: state.extras.panels.work_snoozed.clone(),
        }
    }

    /// Whether `state` holds these inputs: the threads and panels by stamp, and by value only
    /// when their stamp moved, without copies.
    fn matches(&mut self, state: &ChatState) -> bool {
        // CDXC:Coordinators 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            threads,
            held_threads,
            own_work,
            messages,
            last_id,
            last_has_words: had_words,
            panels,
            answers,
            answer_versions,
            worked: was_worked,
            snoozed,
        } = self;
        if *messages != state.messages.composed.len()
            || last_id
                != state
                    .messages
                    .composed
                    .last()
                    .map_or("", |message| message.id.as_str())
            || *had_words != last_has_words(state)
            || *was_worked != worked(state)
            || !own_work.same_as(&state.session.session_work)
        {
            return false;
        }
        let threads_now = state.session.coordinator_threads.stamp();
        if *threads != threads_now {
            let held_work = held_threads
                .as_deref()
                .and_then(|threads| threads.get("work"));
            if held_work != work_of(state) {
                return false;
            }
            *threads = threads_now;
            // The threads held now, so the ones they replaced are not kept alive here.
            *held_threads = (*state.session.coordinator_threads).clone();
        }
        let panels_now = state.extras.panels.stamp();
        if *panels != panels_now {
            if *answers != state.extras.panels.board_answers
                || *answer_versions != state.extras.panels.board_answer_versions
                || *snoozed != state.extras.panels.work_snoozed
            {
                return false;
            }
            *panels = panels_now;
        }
        true
    }
}

/// Kept cards: their inputs, the clock they were built at, the moment their first age changes,
/// and the cards with the open asks.
pub type KeptWork = (
    WorkInputs,
    i64,
    Option<i64>,
    (crate::document::SharedValue, Vec<OpenAsk>),
);

/// Whether `dock_with`'s `rows` are hidden given `work_dock_hidden`.
fn dock_is_hidden(
    rows: &[Value],
    hidden_keys: Option<&std::collections::BTreeSet<String>>,
) -> bool {
    hidden_keys.is_some_and(|keys| rows.iter().all(|row| keys.contains(text(row, "key"))))
        && !rows.iter().any(super::dock::stops_agent)
}

/// The keys of the rows currently in the dock (`HideWorkDock`), without rebuilding markdown,
/// buttons, Recent, Statuses or Being built.
pub fn dock_row_keys(
    state: &ChatState,
    context: &ChatContext,
) -> std::collections::BTreeSet<String> {
    let now_ms = context.now_millis();
    let mut keys = std::collections::BTreeSet::new();
    let secrets = crate::extras::secret_requests::dock_rows(state);
    keys.extend(secrets.iter().map(|(_, row)| text(row, "key").to_string()));
    let asks = crate::extras::owner_asks::dock_rows(state);
    keys.extend(asks.iter().map(|(_, row)| text(row, "key").to_string()));
    for row in crate::extras::dock_approvals::rows(state) {
        let key = text(&row, "key");
        if !key.is_empty() {
            keys.insert(key.to_string());
        }
    }
    let mut open_question_page_ids = std::collections::BTreeSet::new();
    for asker in crate::questions::open_questions::all_unanswered_at(state, now_ms) {
        if !asker.seen_only {
            keys.insert(format!("dock-questions:{}", asker.id));
            if matches!(
                asker.kind,
                crate::transcript::open_questions::AskerKind::Page
            ) && !asker.id.is_empty()
            {
                open_question_page_ids.insert(asker.id.to_ascii_lowercase());
            }
        }
    }
    if let Some(items) = state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["items"].as_array())
    {
        for item in items {
            if item["open"] != true {
                continue;
            }
            let tag = text(item, "tag");
            if tag.is_empty() {
                continue;
            }
            if !open_question_page_ids.is_empty()
                && text_references_any_page(
                    &format!("{}\n{}", text(item, "title"), text(item, "detail")),
                    &open_question_page_ids,
                )
            {
                continue;
            }
            let key = format!("needs-you:{tag}");
            if state
                .extras
                .panels
                .board_answer_for(&key, text(item, "askedAt"))
                .is_some()
                || snoozed(item, &key, state, now_ms)
            {
                continue;
            }
            keys.insert(key);
        }
    }
    if let Some(items) =
        crate::extras::work_source::work_of(state).and_then(|work| work["items"].as_array())
    {
        for item in items {
            if text(item, "status") == "dropped" {
                continue;
            }
            let reference = text(item, "ref");
            for ask in item["asks"].as_array().into_iter().flatten() {
                if ask["open"] != true {
                    continue;
                }
                if !open_question_page_ids.is_empty()
                    && ask_references_any_page(ask, &open_question_page_ids)
                {
                    continue;
                }
                let key = format!("work-ask:{reference}:{}", text(ask, "tag"));
                if state
                    .extras
                    .panels
                    .board_answer_for(&key, text(ask, "askedAt"))
                    .is_some()
                    || snoozed(ask, &key, state, now_ms)
                {
                    continue;
                }
                keys.insert(key);
            }
            if let Some(key) = done_answer_key(item) {
                if !item_covered_by_open_live_page(state, item)
                    && state.extras.panels.board_answer_for(&key, "").is_none()
                {
                    keys.insert(key);
                }
            }
            if text(item, "status") == "needs" {
                if let Some(thread) = waiting_user_thread(item) {
                    let key = if text(item, "kind") == "thread" {
                        text(item, "key").to_string()
                    } else {
                        format!(
                            "work-thread-wait:{reference}:{}:{}",
                            text(thread, "projectId"),
                            text(thread, "sessionId")
                        )
                    };
                    keys.insert(key);
                }
            }
            if text(item, "status") == "blocked"
                && !item["asks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|ask| ask["open"] == true && ask["holds"] == true)
            {
                keys.insert(format!("work-dock:{reference}:blocked"));
            }
        }
    }
    keys
}

/// Everything [`dock_with`] reads besides the clock and the pure fold/hide toggles, kept beside
/// the dock it built (`document::AssembleCache`), so an event that moves nothing here (or a
/// `loadPageQuestionCounts` in-flight toggle, or toggling Inbox collapse) does not rebuild every
/// row from scratch.
#[derive(Clone, Debug, PartialEq)]
pub struct DockInputs {
    threads: u64,
    held_threads: Option<crate::document::SharedValue>,
    own_work: crate::state::Stamped<Option<Value>>,
    needs_you: Option<Value>,
    askers: crate::state::Stamped<Vec<crate::transcript::open_questions::Asker>>,
    questions: crate::questions::forms::QuestionsInputs,
    pending_approval: Option<crate::questions::pending_approval::PendingApproval>,
    prompt_key: Option<String>,
    notice_error: Option<String>,
    settled_approval: Option<Value>,
    terminal_notice: Option<Value>,
    prompt: Option<Value>,
    secret_requests: Option<Value>,
    snoozed_waits: Option<Value>,
    owner_asks: Option<Value>,
    owner_asks_answering: std::collections::BTreeSet<String>,
    agent: Option<String>,
    autopilot: Option<Value>,
    relayed_approvals: crate::extras::relayed_approvals::RelayedApprovalsState,
    resource_index: crate::state::Stamped<crate::questions::resource_index::ResourceIndex>,
    queue_prompts: crate::state::Stamped<Option<Vec<Value>>>,
    later_question_ids: crate::state::Stamped<Vec<String>>,
    later_question_until: BTreeMap<String, i64>,
    removed_question_ids: crate::state::Stamped<Vec<String>>,
    retired_page_ids: Vec<String>,
    opened_page_ids: Vec<String>,
    read_ping_keys: Vec<String>,
    reminded_question_ids: Vec<String>,
    title: Option<String>,
    session_id: String,
    turns: (usize, String, String, Option<String>),
    /// `one_click` reads `messages.composed` for form askers; track its length & compose gen.
    composed_len: usize,
    compose_generation: u64,
    utc_offset_minutes: i32,
    clock_format: crate::state::ClockFormat,
    /// Panels stamp + only the fields `dock_with` actually reads.
    panels_stamp: u64,
    board_answers: BTreeMap<String, String>,
    board_answer_versions: BTreeMap<String, String>,
    status_note_reopening: std::collections::BTreeSet<String>,
    work_snoozed: BTreeMap<String, crate::state::WorkSnoozeEntry>,
    page_question_counts: BTreeMap<String, (u64, u64, u64)>,
    answered_page_ids: std::collections::BTreeSet<String>,
    pending_page_submits: BTreeMap<String, crate::state::PendingPageSubmit>,
    pending_page_withdrawals: BTreeMap<String, crate::state::PendingPageWithdrawal>,
    pending_page_updates: BTreeMap<String, crate::state::PendingPageUpdate>,
    secret_request_optimistic_closed: BTreeMap<String, String>,
    command_runs: BTreeMap<String, Value>,
    inbox_pings_read: (
        std::collections::BTreeSet<String>,
        std::collections::BTreeSet<String>,
    ),
    inbox_statuses_all: bool,
    inbox_review: super::inbox_review::ReviewState,
    inbox_statuses_section_all: std::collections::BTreeMap<String, bool>,
    suggestion_queue: crate::extras::suggestion_queue::SuggestionQueueState,
    being_built_reading: Option<String>,
    being_built_dropped: std::collections::BTreeSet<String>,
    being_built_restarted: std::collections::BTreeSet<String>,
    inbox_catch_up: crate::extras::inbox_catch_up::CatchUpState,
    last_mark_all_read: Option<crate::state::MarkAllReadUndo>,
    taken_back_notice: Option<crate::state::TakenBackNotice>,
    starred_page_ids: Vec<String>,
    starring: BTreeMap<String, (bool, u64)>,
    inbox_dismiss_all: Option<crate::extras::inbox_dismiss_all::DismissAll>,
    inbox_snooze_all: Option<crate::extras::inbox_snooze_all::SnoozeAll>,
    /// Pure UI fold/hide toggles: when ONLY these changed, the kept dock is patched in place.
    work_dock_hidden: Option<std::collections::BTreeSet<String>>,
    inbox_pings_folded: bool,
    inbox_statuses_folded: bool,
    inbox_statuses_section_folded: std::collections::BTreeMap<String, bool>,
    being_built_open: bool,
}

enum DockMatch {
    Same,
    OnlyToggles,
    Changed,
}

impl DockInputs {
    fn of(state: &ChatState, context: &ChatContext, turns: &[Turn]) -> Self {
        let p = &state.extras.panels;
        Self {
            threads: state.session.coordinator_threads.stamp(),
            held_threads: (*state.session.coordinator_threads).clone(),
            own_work: state.session.session_work.clone(),
            needs_you: state.session.needs_you.clone(),
            askers: state.transcript_view.askers.clone(),
            questions: crate::questions::forms::QuestionsInputs::of(&state.questions),
            pending_approval: state.questions.pending_approval.clone(),
            prompt_key: state.questions.prompt_key.clone(),
            notice_error: state.questions.notice_error.clone(),
            settled_approval: state.questions.settled_approval.clone(),
            terminal_notice: state.session.terminal_notice.clone(),
            prompt: state.session.prompt.clone(),
            secret_requests: state.session.secret_requests.clone(),
            snoozed_waits: state.session.snoozed_waits.clone(),
            owner_asks: state.session.owner_asks.clone(),
            owner_asks_answering: state.extras.panels.owner_asks_answering.clone(),
            agent: state.session.agent.clone(),
            autopilot: state.session.autopilot.clone(),
            relayed_approvals: state.extras.relayed_approvals.clone(),
            resource_index: state.session.resource_index.clone(),
            queue_prompts: state.session.queue_prompts.clone(),
            later_question_ids: state.session.later_question_ids.clone(),
            later_question_until: state.session.later_question_until.clone(),
            removed_question_ids: state.session.removed_question_ids.clone(),
            retired_page_ids: state.session.retired_page_ids.clone(),
            opened_page_ids: state.session.opened_page_ids.clone(),
            read_ping_keys: state.session.read_ping_keys.clone(),
            reminded_question_ids: state.session.reminded_question_ids.clone(),
            title: state.core.title.clone(),
            session_id: state.identity.session_id.clone(),
            turns: turns_mark(turns),
            composed_len: state.messages.composed.len(),
            compose_generation: state.messages.compose_generation,
            utc_offset_minutes: context.utc_offset_minutes,
            clock_format: context.clock_format,
            panels_stamp: p.stamp(),
            board_answers: p.board_answers.clone(),
            board_answer_versions: p.board_answer_versions.clone(),
            status_note_reopening: p.status_note_reopening.clone(),
            work_snoozed: p.work_snoozed.clone(),
            page_question_counts: p.page_question_counts.clone(),
            answered_page_ids: p.answered_page_ids.clone(),
            pending_page_submits: p.pending_page_submits.clone(),
            pending_page_withdrawals: p.pending_page_withdrawals.clone(),
            pending_page_updates: p.pending_page_updates.clone(),
            secret_request_optimistic_closed: p.secret_request_optimistic_closed.clone(),
            command_runs: p.command_runs.clone(),
            inbox_pings_read: (p.inbox_pings.read.clone(), p.inbox_pings.unread.clone()),
            inbox_statuses_all: p.inbox_statuses.all,
            inbox_review: p.inbox_review.clone(),
            inbox_statuses_section_all: p.inbox_statuses.all_map(),
            suggestion_queue: p.suggestion_queue.clone(),
            being_built_reading: p.being_built.reading.clone(),
            being_built_dropped: p.being_built.dropped.clone(),
            being_built_restarted: p.being_built.restarted.clone(),
            inbox_catch_up: p.inbox_catch_up.clone(),
            last_mark_all_read: p.last_mark_all_read.clone(),
            taken_back_notice: p.taken_back_notice.clone(),
            starred_page_ids: state.session.starred_page_ids.clone(),
            starring: state.questions.later.starring.clone(),
            inbox_dismiss_all: p.inbox_dismiss_all.clone(),
            inbox_snooze_all: p.inbox_snooze_all.clone(),
            work_dock_hidden: p.work_dock_hidden.clone(),
            inbox_pings_folded: p.inbox_pings.folded,
            inbox_statuses_folded: p.inbox_statuses.folded,
            inbox_statuses_section_folded: p.inbox_statuses.folded_map(),
            being_built_open: p.being_built.open,
        }
    }

    fn compare(&mut self, state: &ChatState, context: &ChatContext, turns: &[Turn]) -> DockMatch {
        let Self {
            threads,
            held_threads,
            own_work,
            needs_you,
            askers,
            questions,
            pending_approval,
            prompt_key,
            notice_error,
            settled_approval,
            terminal_notice,
            prompt,
            secret_requests,
            snoozed_waits,
            owner_asks,
            owner_asks_answering,
            agent,
            autopilot,
            relayed_approvals,
            resource_index,
            queue_prompts,
            later_question_ids,
            later_question_until,
            removed_question_ids,
            retired_page_ids,
            opened_page_ids,
            read_ping_keys,
            reminded_question_ids,
            title,
            session_id,
            turns: mark,
            composed_len,
            compose_generation,
            utc_offset_minutes,
            clock_format,
            panels_stamp,
            board_answers,
            board_answer_versions,
            status_note_reopening,
            work_snoozed,
            page_question_counts,
            answered_page_ids,
            pending_page_submits,
            pending_page_withdrawals,
            pending_page_updates,
            secret_request_optimistic_closed,
            command_runs,
            inbox_pings_read,
            inbox_statuses_all,
            inbox_review,
            inbox_statuses_section_all,
            suggestion_queue,
            being_built_reading,
            being_built_dropped,
            being_built_restarted,
            inbox_catch_up,
            last_mark_all_read,
            taken_back_notice,
            starred_page_ids,
            starring,
            inbox_dismiss_all,
            inbox_snooze_all,
            work_dock_hidden,
            inbox_pings_folded,
            inbox_statuses_folded,
            inbox_statuses_section_folded,
            being_built_open,
        } = self;
        let base_same = *mark == turns_mark(turns)
            && *composed_len == state.messages.composed.len()
            && *compose_generation == state.messages.compose_generation
            && *utc_offset_minutes == context.utc_offset_minutes
            && *clock_format == context.clock_format
            && own_work.same_as(&state.session.session_work)
            && *needs_you == state.session.needs_you
            && askers.same_as(&state.transcript_view.askers)
            && questions.matches(&state.questions)
            && *pending_approval == state.questions.pending_approval
            && *prompt_key == state.questions.prompt_key
            && *notice_error == state.questions.notice_error
            && *settled_approval == state.questions.settled_approval
            && *terminal_notice == state.session.terminal_notice
            && *prompt == state.session.prompt
            && *secret_requests == state.session.secret_requests
            && *snoozed_waits == state.session.snoozed_waits
            && *owner_asks == state.session.owner_asks
            && *owner_asks_answering == state.extras.panels.owner_asks_answering
            && *agent == state.session.agent
            && *autopilot == state.session.autopilot
            && *relayed_approvals == state.extras.relayed_approvals
            && resource_index.same_as(&state.session.resource_index)
            && queue_prompts.same_as(&state.session.queue_prompts)
            && later_question_ids.same_as(&state.session.later_question_ids)
            && *later_question_until == state.session.later_question_until
            && removed_question_ids.same_as(&state.session.removed_question_ids)
            && *opened_page_ids == state.session.opened_page_ids
            && *read_ping_keys == state.session.read_ping_keys
            && *reminded_question_ids == state.session.reminded_question_ids
            && *title == state.core.title
            && *session_id == state.identity.session_id;
        if !base_same {
            return DockMatch::Changed;
        }
        let threads_now = state.session.coordinator_threads.stamp();
        if *threads != threads_now {
            let held_work = held_threads
                .as_deref()
                .and_then(|threads| threads.get("work"));
            if held_work != work_of(state) {
                return DockMatch::Changed;
            }
            *threads = threads_now;
            *held_threads = (*state.session.coordinator_threads).clone();
        }
        let p = &state.extras.panels;
        let p_now = p.stamp();
        if *panels_stamp == p_now {
            return DockMatch::Same;
        }
        if *board_answers != p.board_answers
            || *board_answer_versions != p.board_answer_versions
            || *status_note_reopening != p.status_note_reopening
            || *work_snoozed != p.work_snoozed
            || *page_question_counts != p.page_question_counts
            || *answered_page_ids != p.answered_page_ids
            || *pending_page_submits != p.pending_page_submits
            || *secret_request_optimistic_closed != p.secret_request_optimistic_closed
            || *command_runs != p.command_runs
            || inbox_pings_read.0 != p.inbox_pings.read
            || inbox_pings_read.1 != p.inbox_pings.unread
            || *inbox_statuses_all != p.inbox_statuses.all
            || *inbox_review != p.inbox_review
            || *inbox_statuses_section_all != p.inbox_statuses.all_map()
            || *suggestion_queue != p.suggestion_queue
            || *being_built_reading != p.being_built.reading
            || *being_built_dropped != p.being_built.dropped
            || *being_built_restarted != p.being_built.restarted
            || *inbox_catch_up != p.inbox_catch_up
            || *last_mark_all_read != p.last_mark_all_read
            || *taken_back_notice != p.taken_back_notice
            || *starred_page_ids != state.session.starred_page_ids
            || *starring != state.questions.later.starring
            || *inbox_dismiss_all != p.inbox_dismiss_all
            || *inbox_snooze_all != p.inbox_snooze_all
            || *retired_page_ids != state.session.retired_page_ids
            || *pending_page_withdrawals != p.pending_page_withdrawals
            || *pending_page_updates != p.pending_page_updates
        {
            return DockMatch::Changed;
        }
        let toggles_moved = *work_dock_hidden != p.work_dock_hidden
            || *inbox_pings_folded != p.inbox_pings.folded
            || *inbox_statuses_folded != p.inbox_statuses.folded
            || *inbox_statuses_section_folded != p.inbox_statuses.folded_map()
            || *being_built_open != p.being_built.open;
        *panels_stamp = p_now;
        if toggles_moved {
            *work_dock_hidden = p.work_dock_hidden.clone();
            *inbox_pings_folded = p.inbox_pings.folded;
            *inbox_statuses_folded = p.inbox_statuses.folded;
            *inbox_statuses_section_folded = p.inbox_statuses.folded_map();
            *being_built_open = p.being_built.open;
            DockMatch::OnlyToggles
        } else {
            DockMatch::Same
        }
    }
}

/// Kept dock: its inputs, the clock it was built at, the moment any age/countdown/midnight on it
/// moves, and the shared JSON value.
pub type KeptDock = (DockInputs, i64, Option<i64>, crate::document::SharedValue);

/// When `dock_with` next reads differently with nothing but the clock moving.
fn dock_changes_at(
    state: &ChatState,
    context: &ChatContext,
    dock: &Value,
    now_ms: i64,
) -> Option<i64> {
    // Live countdowns / in-flight optimistic timestamps refresh on every clock move.
    if state
        .extras
        .panels
        .last_mark_all_read
        .as_ref()
        .is_some_and(|undo| undo.expires_at_ms > now_ms)
        || (state.extras.panels.taken_back_notice.as_ref())
            .is_some_and(|notice| notice.until_ms > now_ms)
        || state.extras.panels.inbox_dismiss_all.is_some()
        || (state.extras.panels.inbox_snooze_all.as_ref())
            .is_some_and(|press| press.expires_at_ms > now_ms)
        || !state.questions.later.removing.is_empty()
        || !state.questions.later.opening.is_empty()
        || state
            .session
            .autopilot
            .as_ref()
            .and_then(|ap| ap["card"]["state"].as_str())
            == Some("answersAt")
    {
        return Some(now_ms);
    }
    let next_age = |at: i64| crate::transcript::message_time::age_label_changes_at(now_ms, at);
    let mut earliest: Option<i64> = None;
    let mut note = |at: i64| {
        if at > now_ms {
            earliest = Some(earliest.map_or(at, |e| e.min(at)));
        }
    };
    if let Some(at) = snoozes_end_at(state, now_ms) {
        note(at);
    }
    if let Some(at) = reset_countdown_changes_at(state, now_ms) {
        note(at);
    }
    // Next local midnight (for `inbox_statuses::sent_label`: Today -> hours -> Weekday -> Date).
    if dock["statuses"].is_object() {
        let offset_ms = i64::from(context.utc_offset_minutes) * 60_000;
        let local_ms = now_ms + offset_ms;
        let next_local_day = (local_ms.div_euclid(DAY_MS) + 1) * DAY_MS;
        note(next_local_day - offset_ms);
        // Finished notes can be the only ticking rows. They come from needsYou.statuses,
        // outside the asks and pages checked below.
        for row in dock["statuses"]["rows"].as_array().into_iter().flatten() {
            if let Some(at) = row["at"].as_i64() {
                // A suggestion says hours only once its day is over (`sent_label`).
                let today = next_local_day - DAY_MS - offset_ms;
                if row["section"] != "suggestions" || (now_ms - 2 * DAY_MS..today).contains(&at) {
                    note(next_age(at));
                }
            }
        }
    }
    // Every `at` in `work` items, asks, `needs_you`, `askers`, `recent`, `beingBuilt`, `statuses`.
    if let Some(items) = work_of(state).and_then(|w| w["items"].as_array()) {
        for item in items {
            if let Some(at) = at_ms(text(item, "at")) {
                note(next_age(at));
                note(at + DAY_MS + 1);
            }
            for ask in item["asks"].as_array().into_iter().flatten() {
                if let Some(at) = at_ms(text(ask, "askedAt")) {
                    note(next_age(at));
                    note(at + DAY_MS + 1);
                }
                if let Some(at) = at_ms(text(ask, "settledAt")) {
                    note(next_age(at));
                    note(at + super::recent_answers::RECENT_KEPT_MS + 1);
                }
            }
        }
    }
    if let Some(pages) = work_of(state).and_then(|w| w["beingBuilt"].as_array()) {
        for page in pages {
            if let Some(at) = at_ms(text(page, "askedAt")) {
                note(next_age(at));
            }
        }
    }
    if let Some(items) = state
        .session
        .needs_you
        .as_ref()
        .and_then(|v| v["items"].as_array())
    {
        for item in items {
            if let Some(at) = at_ms(text(item, "askedAt")) {
                note(next_age(at));
                note(at + DAY_MS + 1);
            }
            if let Some(at) = at_ms(text(item, "settledAt")) {
                note(next_age(at));
                note(at + super::recent_answers::RECENT_KEPT_MS + 1);
            }
        }
    }
    for asker in state.transcript_view.askers.iter() {
        if let Some(at) = asker.outside_answered_at.or(asker.at) {
            note(next_age(at));
            note(at + DAY_MS + 1);
            note(at + super::recent_answers::RECENT_KEPT_MS + 1);
        }
    }
    for row in dock["recent"].as_array().into_iter().flatten() {
        if let Some(at) = row["at"].as_i64() {
            note(next_age(at));
            note(at + super::recent_answers::RECENT_KEPT_MS + 1);
        }
        if let Some(until) = row["undoUntilMs"].as_i64() {
            note(until + 1);
        }
    }
    for pending in state.extras.panels.pending_page_withdrawals.values() {
        if pending.undo_until_ms > now_ms {
            note(pending.undo_until_ms + 1);
        }
    }
    earliest
}

/// Applies only the pure fold/hide toggle flags to an already-built dock value.
fn patch_dock_toggles(dock: &Value, state: &ChatState) -> Value {
    if !dock.is_object() {
        return dock.clone();
    }
    let mut next = dock.clone();
    let p = &state.extras.panels;
    if let Some(rows) = next["rows"].as_array() {
        let hidden = dock_is_hidden(rows, p.work_dock_hidden.as_ref());
        next["hidden"] = json!(hidden);
    }
    if next["pings"].is_object() {
        let folded = p.inbox_pings.folded;
        next["pings"]["folded"] = json!(folded);
        next["pings"]["toggle"] = json!({
            "type": "inboxPings",
            "op": if folded { "unfold" } else { "fold" },
        });
    }
    if next["statuses"].is_object() {
        let folded = p.inbox_statuses.folded;
        next["statuses"]["folded"] = json!(folded);
        next["statuses"]["toggle"] = json!({
            "type": "inboxStatuses",
            "op": if folded { "unfold" } else { "fold" },
        });
        if let Some(sections) = next["statuses"]["sections"].as_array_mut() {
            for section in sections {
                let id = section["id"].as_str().unwrap_or_default().to_string();
                let folded = p
                    .inbox_statuses
                    .sections
                    .get(&id)
                    .is_some_and(|fold| fold.folded);
                section["folded"] = json!(folded);
                section["toggle"] = super::inbox_statuses::section_toggle(&id, folded);
            }
        }
    }
    if next["beingBuilt"].is_object() {
        let open = p.being_built.open;
        next["beingBuilt"]["open"] = json!(open);
        next["beingBuilt"]["toggle"] = json!({
            "type": "beingBuilt",
            "op": if open { "close" } else { "open" },
        });
    }
    next
}

/// [`dock_with`], reused while its inputs hold and no age/countdown/midnight on it moved.
pub fn dock_kept(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptDock>,
    turns: &[Turn],
) -> crate::document::SharedValue {
    let now_ms = context.now_millis();
    if let Some((inputs, built_at, changes_at, value)) = kept.as_mut() {
        if now_ms >= *built_at && changes_at.is_none_or(|at| now_ms < at) {
            match inputs.compare(state, context, turns) {
                DockMatch::Same => return value.clone(),
                DockMatch::OnlyToggles => {
                    let patched =
                        crate::document::SharedValue::from(patch_dock_toggles(value, state));
                    *value = patched.clone();
                    return patched;
                }
                DockMatch::Changed => {}
            }
        }
    }
    let dock = dock_with(state, context, turns);
    let changes_at = dock_changes_at(state, context, &dock, now_ms);
    let shared = crate::document::SharedValue::from(dock);
    *kept = Some((
        DockInputs::of(state, context, turns),
        now_ms,
        changes_at,
        shared.clone(),
    ));
    shared
}

/// [`project`], reused while its inputs hold and no age on it moved.
pub fn project_kept(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptWork>,
    turns: &[Turn],
) -> (crate::document::SharedValue, Vec<OpenAsk>) {
    // Not a coordinator, or a gxserver that sends no work: nothing to build or keep.
    if crate::extras::work_source::work_of(state).is_none() {
        *kept = None;
        return (json!([]).into(), Vec::new());
    }
    let now_ms = context.now_millis();
    if let Some((was, built_at, changes_at, value)) = kept.as_mut() {
        if now_ms >= *built_at && changes_at.is_none_or(|at| now_ms < at) && was.matches(state) {
            return value.clone();
        }
    }
    let (cards, asks) = project_with(state, context, turns);
    let changes_at = ages_change_at(state, &cards, now_ms);
    let value = (crate::document::SharedValue::from(cards), asks);
    *kept = Some((WorkInputs::of(state), now_ms, changes_at, value.clone()));
    value
}

/// Every question tag a work item asks (open or settled), uppercased. A form or one-click
/// question in a reply whose tags are all among them is that ask, already drawn as its card.
///
/// CDXC:Coordinators 2026-11-10 DECISION:
/// User, after answering the same question twice (Q2169, Q2171): the coordinator had asked it as
/// one-click links in its reply and again with `item ask --tag`, so the pill under the reply and
/// the ask card below it both waited on him. A question is drawn once, as the ask card: a form or
/// one-click question whose tags all belong to item asks is not drawn and does not count in the
/// ? pill, and answering either settles both (gxserver settles the ask from the chat's answers;
/// the core treats the form as answered once its ask is).
pub fn card_tags(state: &ChatState) -> std::collections::BTreeSet<String> {
    crate::extras::work_source::work_of(state)
        .and_then(|work| work.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|item| item["asks"].as_array().into_iter().flatten())
        .map(|ask| text(ask, "tag").to_ascii_uppercase())
        .filter(|tag| !tag.is_empty())
        .collect()
}

/// Whether a form or question page asking `tags` is covered by item asks ([`card_tags`]).
pub fn covered_by_cards(tags: &[String], cards: &std::collections::BTreeSet<String>) -> bool {
    !tags.is_empty()
        && tags
            .iter()
            .all(|tag| cards.contains(&tag.to_ascii_uppercase()))
}
