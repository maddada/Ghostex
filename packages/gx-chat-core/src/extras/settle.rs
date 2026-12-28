//! What family f has to do before a document can be assembled.
//!
//! [`crate::extras::document`] is pure, the way `crate::document::assemble` needs it to be, but
//! several of family f's values are carried rather than derived: the stint word only changes when
//! a stint begins, the loading stage only advances on a timer, the task fold resets when the plan
//! changes, the search cursor re-anchors against the rows it can still see, and the terminal tail
//! sheet retires with the refusal that opened it. All of that is the mutating half of the
//! TypeScript's `publish`, so it runs here, once per event, before the document is built.

use serde_json::Value;

use crate::effect::Effect;
use crate::event::Event;
use crate::extras::panels::FLEET_CLOCK_TICK_MS;
use crate::extras::{
    coordinator_threads, panels, save_markdown, search, subagent, subagent_rows, terminal_tail,
    working_strip,
};
use crate::session::timers::TimerTable;
use crate::state::{
    ChatContext, ChatState, LOADING_STAGE_BLANK, LOADING_STAGE_INDICATOR, LOADING_STAGE_RETRY,
};
use crate::wire::RpcOutcome;

/// Settles family f's carried state for this event and returns whatever it has to ask the host
/// for.
///
/// One of the six uniform per-family hooks `crate::dispatch::events::dispatch` runs in a fixed
/// order. Ids come off the core's one allocator, taken out for the call and written back, so the
/// same inputs always produce the same ids and a late answer to a retired read cannot reach
/// another family.
pub fn settle(state: &mut ChatState, event: &Event, context: &ChatContext) -> Vec<Effect> {
    // Catch up's held answers and Dismiss all allocate ids of their own, so they go before the ones
    // below.
    let mut effects = match event {
        Event::Tick => {
            let mut sent = crate::extras::inbox_catch_up::held::tick(state, context);
            sent.extend(crate::extras::inbox_dismiss_all::tick(state, context));
            sent
        }
        Event::RpcSettled {
            request_id,
            outcome,
        } => crate::extras::inbox_catch_up::held::settle(
            state,
            *request_id,
            outcome.as_ref(),
            context,
        ),
        _ => Vec::new(),
    };
    let mut allocated = state.core.next_request_id;
    effects.extend(settle_with_ids(state, event, context, || {
        allocated += 1;
        allocated
    }));
    state.core.next_request_id = allocated;
    effects
}

fn settle_with_ids(
    state: &mut ChatState,
    event: &Event,
    context: &ChatContext,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    match event {
        Event::RpcSettled {
            request_id,
            outcome,
        } => {
            let answer = match outcome.as_ref() {
                RpcOutcome::Ok { result } => Ok(result),
                RpcOutcome::Err { message, .. } => Err(message.clone()),
            };
            if let Some(more) = crate::extras::session_details::settle::settle_rpc(
                state,
                *request_id,
                outcome.as_ref(),
                context,
                &mut next_request_id,
            ) {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::where_pill::settle_rpc(state, *request_id, outcome.as_ref(), context)
            {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::branch_picker::settle_rpc(state, *request_id, outcome.as_ref())
            {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::boosts::settle_rpc(state, *request_id, outcome.as_ref())
            {
                effects.extend(more);
            } else if let Some(more) = subagent::settle_rpc(
                &mut state.extras.subagent,
                *request_id,
                answer.clone(),
                context,
                next_request_id(),
            ) {
                effects.extend(more);
            } else if let Some(more) = save_markdown::settle_rpc(
                &mut state.extras.save_markdown,
                *request_id,
                answer.clone(),
                next_request_id(),
            ) {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::work_cards::settle_page_counts(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) =
                crate::transcript::page_labels::settle_rpc(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) = crate::extras::coordinator_board::wait_out_answer(
                state,
                *request_id,
                outcome.as_ref(),
                context,
            ) {
                effects.extend(more);
            } else if let Some(more) = crate::extras::coordinator_board::settle_answer(
                state,
                *request_id,
                answer.clone(),
                next_request_id(),
            ) {
                crate::extras::coordinator_board::draw_answers(state, context);
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::autopilot::settle_toggle(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) = crate::extras::chat_extensions::settle_rpc(
                state,
                *request_id,
                answer.clone(),
                context,
            ) {
                effects.extend(more);
            } else if let Some(more) = crate::extras::autopilot_card::settle_leave_relayed(
                state,
                *request_id,
                answer.clone(),
            ) {
                effects.extend(more);
            } else if let Some(more) = crate::extras::collab::settle(
                state,
                *request_id,
                answer.clone(),
                match outcome.as_ref() {
                    RpcOutcome::Err { code, .. } => code.as_deref(),
                    RpcOutcome::Ok { .. } => None,
                },
            ) {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::being_built::settle(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if crate::extras::row_snooze::settle(state, *request_id, answer.is_err()) {
                // Nothing more: the row's own snooze says how it went.
            } else if let Some(more) =
                crate::extras::inbox_pings::settle(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::work_source::settle_topic(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::coordinator_board::settle_change(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::needs_you_command::settle_rpc(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if coordinator_threads::settle_read(
                &mut state.extras.panels,
                *request_id,
                answer.clone(),
            ) {
            } else if let Some(more) = coordinator_threads::settle_open(
                &mut state.extras.panels,
                *request_id,
                answer.clone(),
            ) {
                effects.extend(more);
            } else if let Some(more) =
                crate::extras::side_chats::settle(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) = crate::extras::secret_requests::settle_attachment(
                state,
                *request_id,
                answer.clone(),
            ) {
                effects.extend(more);
            } else if crate::extras::secret_requests::settle(state, *request_id, answer.clone()) {
            } else if crate::extras::composer_cards::settle_rpc(state, *request_id, answer.clone())
            {
            } else if let Some(more) =
                crate::extras::relayed_approvals::settle(state, *request_id, answer.clone())
            {
                effects.extend(more);
            } else if let Some(more) =
                settle_terminal_tail_rpc(state, *request_id, answer, context.now_ms)
            {
                effects.extend(more);
            }
        }
        Event::Tick => {
            crate::extras::session_details::settle::settle_stop_all_timeout(state);
            effects.extend(crate::extras::session_details::settle::settle_tick(
                state,
                &mut next_request_id,
            ));
            effects.extend(crate::extras::where_pill::settle_tick(
                state,
                &mut next_request_id,
            ));
            advance_loading_stage(state, context);
            if state.core.timer_fired(SAVED_COPY_LINE) {
                state.core.request_publish();
            }
            // A red Terminal View verdict looks at the screen again by itself.
            if !state.session.is_native()
                && terminal_tail::recheck_due(&mut state.extras.terminal_tail, context.now_ms)
            {
                let request_id = next_request_id();
                state.extras.terminal_tail.hover_request = Some(request_id);
                state.extras.terminal_tail.rechecking = true;
                effects.push(crate::extras::actions::read_terminal_tail(request_id));
            }
            effects.extend(subagent::settle_tick(
                &mut state.extras.subagent,
                context,
                next_request_id(),
            ));
            // The viewer's own projector has its own `onBackfill`, which re-projects and publishes
            // without a state change of its own.
            if state.core.timer_fired(SUBAGENT_BACKFILL) {
                subagent_rows::advance(state, context);
                state.core.request_publish();
            }
            // `setInterval(() => this.republish(), FLEET_CLOCK_TICK_MS)` in `native-panels.ts`:
            // an unconditional publish every second while a row's clock moves, whose projection
            // reads the clock afresh. The document is compared at the last publish's clock, so
            // without the request a moving elapsed label never shipped on its own tick.
            if state.core.timer_fired(FLEET_CLOCK) {
                state.core.request_publish();
            }
            crate::extras::composer_cards::settle_tick(state, context);
            // Board answers gxserver never answered go again (`wait_out_answer`).
            if state
                .core
                .timer_fired(crate::extras::coordinator_board::BOARD_ANSWER_RETRY_TIMER)
            {
                effects.extend(crate::extras::coordinator_board::resend_waiting_answers(
                    state,
                    &mut next_request_id,
                ));
            }
            // `setInterval(() => setNow(Date.now()), ACTIVITY_CLOCK_TICK_MS)`: a new clock, so a
            // state change the lifecycle publishes on.
            if state.core.timer_fired(ACTIVITY_CLOCK) {
                state.extras.activity_now_ms = Some(state.core.timer_now(ACTIVITY_CLOCK, context));
                state.core.request_render();
            }
        }
        // The Tasks panel's remembered fold, read once when the chat starts. The Threads list starts
        // back at its first step.
        Event::Start(_) => {
            coordinator_threads::set_step(&mut state.extras.panels, 0);
            effects.extend([Effect::ReadStorage {
                key: panels::tasks_collapsed_key(),
            }]);
        }
        Event::StorageLoaded { key, value }
            if crate::extras::coordinator_quality::is_hidden_key(key) =>
        {
            crate::extras::coordinator_quality::collapsed_loaded(state, key, value.as_deref());
        }
        Event::StorageLoaded { key, value }
            if crate::composer::compact_prompt::is_dismissed_key(key) =>
        {
            crate::composer::compact_prompt::dismissed_loaded(state, key, value.as_deref());
        }
        Event::StorageLoaded { key, value } if *key == panels::tasks_collapsed_key() => {
            state.extras.panels.tasks_collapsed = panels::read_tasks_collapsed(value.as_deref());
        }
        Event::StorageLoaded { key, value }
            if *key == crate::extras::session_details::state::collapsed_key() =>
        {
            crate::extras::session_details::settle::settle_collapsed(state, value.as_deref());
        }
        _ => {}
    }
    crate::extras::session_details::settle::prune_stopping(state);
    reconcile_inbox_optimistic(state);
    effects.extend(crate::extras::where_pill::read_if_due(
        state,
        &mut next_request_id,
    ));
    effects.extend(crate::extras::boosts::read_if_due(
        state,
        &mut next_request_id,
    ));
    effects.extend(crate::extras::coordinator_quality::read_hidden(state));
    effects.extend(crate::composer::compact_prompt::read_dismissed(state));
    // The open "N more" list follows the threads: a new revision on a frame reads it again.
    effects.extend(coordinator_threads::read_all_threads(
        &mut state.extras.panels,
        state.session.coordinator_threads.as_deref(),
        &mut next_request_id,
    ));
    // `project()` runs at the two moments the page, the agent path or the working flag can move
    // (a restart, a finished read), both of which have already happened by the time this line
    // runs.
    subagent_rows::refresh(state, context);
    track_transcript_loading(state, context);
    let working = working(state);
    let tasks = state.session.agent_tasks.clone();
    let presented = crate::session::working::presents_working(state);
    working_strip::settle_working_word(&mut state.extras.working_word, presented, context);
    panels::settle_task_signature(&mut state.extras.panels, tasks.as_ref());
    if state.core.operation_error_code.as_deref() != Some("composerNotReady") {
        terminal_tail::retire(&mut state.extras.terminal_tail);
    }
    if state.session.is_native() {
        state.extras.terminal_tail.tail = None;
        state.extras.terminal_tail.tail_measured_during = None;
        state.extras.terminal_tail.recheck_at_ms = None;
    } else {
        let prompt_open = state.session.prompt.is_some();
        terminal_tail::expire(&mut state.extras.terminal_tail, (working, prompt_open));
    }
    settle_activity_clock(state, context);
    crate::extras::dock_approvals::settle(state, context);
    arm_timers(state, context);
    effects
}

/// Prunes settled optimistic Inbox overlays once gxserver's own state confirms them (and only when
/// `server_inbox_version` is active so no strictly older frame can arrive after pruning).
fn reconcile_inbox_optimistic(state: &mut ChatState) {
    crate::extras::inbox_pings::reconcile(state);
    if state.session.server_inbox_version.is_none() {
        return;
    }
    let has_in_flight_answer = |panels: &crate::state::PanelsState, key: &str| -> bool {
        panels
            .board_answer_requests
            .values()
            .any(|(k, _, _, _)| k == key)
            || panels.board_answer_sends.values().any(|(k, _, _)| k == key)
            || panels.board_answer_waiting.iter().any(|(k, ..)| k == key)
            || panels.board_change_requests.values().any(|req| match req {
                crate::state::PendingBoardChange::MarkNoteSeen { key: k, .. }
                | crate::state::PendingBoardChange::AnswerSuggestion { key: k, .. }
                | crate::state::PendingBoardChange::ReopenTodo { key: k, .. } => k == key,
                _ => false,
            })
    };

    // 1. Reconcile settled `board_answers` when server confirms the item is settled/gone.
    let confirmed_answers: Vec<String> = state
        .extras
        .panels
        .board_answers
        .keys()
        .filter(|key| !has_in_flight_answer(&state.extras.panels, key))
        .filter(|key| is_board_answer_confirmed_by_server(state, key))
        .cloned()
        .collect();
    if !confirmed_answers.is_empty() {
        let panels = &mut state.extras.panels;
        for key in confirmed_answers {
            panels.board_answers.remove(&key);
            panels.board_answer_versions.remove(&key);
        }
    }

    // 2. Reconcile `status_note_reopening` once server clears `seenAt` on the status note.
    let reopened_done: Vec<String> = state
        .extras
        .panels
        .status_note_reopening
        .iter()
        .filter(|id_lower| {
            !state
                .extras
                .panels
                .board_change_requests
                .values()
                .any(|req| {
                    matches!(
                        req,
                        crate::state::PendingBoardChange::MarkNoteSeen { id_lower: k, .. }
                            if k == *id_lower
                    )
                })
        })
        .filter(|id_lower| {
            let note = state
                .session
                .needs_you
                .as_ref()
                .and_then(|v| v["statuses"].as_array())
                .and_then(|rows| {
                    rows.iter().find(|n| {
                        n.get("id")
                            .and_then(Value::as_str)
                            .is_some_and(|s| s.eq_ignore_ascii_case(id_lower))
                    })
                });
            note.is_none_or(|n| {
                n.get("seenAt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty()
            })
        })
        .cloned()
        .collect();
    if !reopened_done.is_empty() {
        for id in reopened_done {
            state.extras.panels.status_note_reopening.remove(&id);
        }
    }

    // 3. Reconcile `work_snoozed` once RPC finished and server confirms this specific operation
    // (never letting an old wire `snoozedUntil` confirm a newer snooze after an intervening
    // unsnooze).
    let mut clear_replaced: Vec<String> = Vec::new();
    let mut confirmed_snoozes: Vec<String> = Vec::new();
    for (key, entry) in &state.extras.panels.work_snoozed {
        if entry.in_flight {
            continue;
        }
        let (_, server_until) = crate::extras::work_cards::ask_snooze_meta(state, key);
        match entry.until_ms {
            Some(_) => {
                if server_until.is_none() && entry.replaced_server_until.is_some() {
                    clear_replaced.push(key.clone());
                } else if server_until.is_some() && server_until != entry.replaced_server_until {
                    confirmed_snoozes.push(key.clone());
                }
            }
            None => {
                if server_until.is_none()
                    || (entry.replaced_server_until.is_some()
                        && server_until != entry.replaced_server_until)
                {
                    confirmed_snoozes.push(key.clone());
                }
            }
        }
    }
    for key in clear_replaced {
        if let Some(entry) = state.extras.panels.work_snoozed.get_mut(&key) {
            entry.replaced_server_until = None;
        }
    }
    if !confirmed_snoozes.is_empty() {
        for key in confirmed_snoozes {
            state.extras.panels.work_snoozed.remove(&key);
        }
    }

    // 4. Reconcile optimistic page withdrawals and update requests once server resource_index
    // reflects them (and no RPC for that page is still in flight).
    let index_view = state.session.resource_index.view();
    let confirmed_withdrawals: Vec<String> = state
        .extras
        .panels
        .pending_page_withdrawals
        .keys()
        .filter(|lower| {
            !state
                .extras
                .panels
                .board_change_requests
                .values()
                .any(|req| {
                    matches!(
                        req,
                        crate::state::PendingBoardChange::WithdrawPage { id_lower, .. }
                        | crate::state::PendingBoardChange::UndoWithdrawPage { id_lower, .. }
                            if id_lower == *lower
                    )
                })
        })
        .filter(|lower| {
            index_view.is_withdrawn_by_user(lower)
                || state
                    .session
                    .retired_page_ids
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(lower))
        })
        .cloned()
        .collect();
    for lower in confirmed_withdrawals {
        state.extras.panels.pending_page_withdrawals.remove(&lower);
    }

    let confirmed_updates: Vec<String> = state
        .extras
        .panels
        .pending_page_updates
        .iter()
        .filter(|(lower, _)| {
            !state
                .extras
                .panels
                .board_change_requests
                .values()
                .any(|req| {
                    matches!(
                        req,
                        crate::state::PendingBoardChange::RequestPageChanges { id_lower, .. }
                            if id_lower == *lower
                    )
                })
        })
        .filter(|(lower, update)| {
            index_view.updating_page(lower).is_some()
                || (!update.in_flight
                    && index_view
                        .page_by_id_ignore_ascii_case(lower)
                        .is_some_and(|e| e.status != "waiting"))
        })
        .map(|(lower, _)| lower.clone())
        .collect();
    for lower in confirmed_updates {
        state.extras.panels.pending_page_updates.remove(&lower);
    }
}

fn is_board_answer_confirmed_by_server(state: &ChatState, key: &str) -> bool {
    fn text<'a>(v: &'a Value, k: &str) -> &'a str {
        v.get(k).and_then(Value::as_str).unwrap_or_default()
    }
    if let Some(tag) = key.strip_prefix("needs-you:") {
        let still_open = state
            .session
            .needs_you
            .as_ref()
            .and_then(|v| v["items"].as_array())
            .is_some_and(|items| {
                items.iter().any(|item| {
                    text(item, "tag") == tag
                        && item["open"] != false
                        && state
                            .extras
                            .panels
                            .board_answer_for(key, text(item, "askedAt"))
                            .is_some()
                })
            });
        return !still_open;
    }
    if let Some(id) = key.strip_prefix("status-note:") {
        let note = state
            .session
            .needs_you
            .as_ref()
            .and_then(|v| v["statuses"].as_array())
            .and_then(|rows| rows.iter().find(|n| text(n, "id").eq_ignore_ascii_case(id)));
        return note.is_none_or(|n| !text(n, "seenAt").trim().is_empty());
    }
    if let Some(rest) = key.strip_prefix("work-ask:") {
        if let Some((reference, tag)) = rest.split_once(':') {
            let still_open = crate::extras::work_source::work_of(state)
                .and_then(|work| work["items"].as_array())
                .and_then(|items| items.iter().find(|item| text(item, "ref") == reference))
                .and_then(|item| item["asks"].as_array())
                .is_some_and(|asks| {
                    asks.iter().any(|ask| {
                        text(ask, "tag") == tag
                            && ask["open"] == true
                            && state
                                .extras
                                .panels
                                .board_answer_for(key, text(ask, "askedAt"))
                                .is_some()
                    })
                });
            return !still_open;
        }
    }
    if let Some(reference) = key.strip_prefix("work-done:") {
        let reference = reference.split(':').next().unwrap_or(reference);
        let item = crate::extras::work_source::work_of(state)
            .and_then(|work| work["items"].as_array())
            .and_then(|items| items.iter().find(|item| text(item, "ref") == reference));
        return item.is_none_or(|item| item["saidDone"] == true || text(item, "status") != "needs");
    }
    false
}

/// Settles transcript search against the rows `transcript::rows::refresh` just produced, then
/// advances any history seek. Runs after `rows::refresh` in `ChatCore::refresh_state` so a newly
/// paged-in transcript page is searched on the turn it arrives instead of a turn late (which
/// dropped matches on the oldest page when `has_more` turned false).
pub fn settle_search(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    // Reduced and Quiet fold the work the way the renderers draw it (`SearchFolds::quiet_style`).
    state.extras.search.folds.quiet_style = state.transcript_view.chat_look.agent_work
        != crate::transcript::chat_look::AgentWork::Default;
    state.extras.search.folds.hidden = state.transcript_view.hidden_work();
    // Serialising every row is only worth it while the search field is open.
    let mut items = if state.extras.search.open {
        transcript_items(state, context)
    } else {
        Vec::new()
    };
    // So are the Summary view's shut replies (`transcript/reply_folds.rs`) and a closed Quiet View
    // line's rows (`transcript/quiet_view.rs`).
    if state.extras.search.open {
        let approvals = crate::extras::relayed_approvals::project(state, context);
        state.extras.search.folds.replies =
            crate::transcript::reply_folds::document(state, context, &approvals, &mut None);
        for rows in
            crate::transcript::quiet_view::closed_rows(state, context, &state.extras.search.folds)
        {
            for row in items.iter_mut().take(rows.end).skip(rows.start) {
                *row = Value::Null;
            }
        }
    }
    state.extras.search.more_unloaded = state.messages.has_more;
    search::settle(&mut state.extras.search, &items);
    search::advance_seek(state, context)
}

/// `computeSessionChatActivity`'s clock: the initializer on the first render, then
/// `useEffect(() => { if (!hasClock) return; setNow(Date.now()); setInterval(...) },
/// [activity?.detectedAt, hasClock])`. A new sample restarts the interval from its own moment,
/// which is what put the strip's ticks on the same records as the TypeScript brain's.
fn settle_activity_clock(state: &mut ChatState, context: &ChatContext) {
    if !state.core.controller_started {
        return;
    }
    let activity = state.session.terminal_activity.as_ref();
    let has_clock = activity.is_some_and(|activity| {
        activity.get("elapsedSeconds").is_some()
            || crate::extras::background_tasks::has_background_task_clock(activity)
    });
    let detected_at = activity
        .and_then(|activity| activity.get("detectedAt"))
        .and_then(Value::as_str)
        .map(str::to_string);
    if state.extras.activity_now_ms.is_none() {
        state.extras.activity_now_ms = Some(context.now_ms);
    }
    let deps = (detected_at, has_clock);
    if state.extras.activity_clock_deps.as_ref() == Some(&deps) {
        return;
    }
    state.extras.activity_clock_deps = Some(deps);
    state.core.timers.cancel(ACTIVITY_CLOCK);
    if has_clock {
        if state.extras.activity_now_ms != Some(context.now_ms) {
            state.extras.activity_now_ms = Some(context.now_ms);
            state.core.request_publish();
        }
        state.core.timers.arm_interval(
            ACTIVITY_CLOCK,
            context.now_ms,
            crate::extras::activity::ACTIVITY_CLOCK_TICK_MS as f64,
        );
    }
}

/// The one live-work flag the strip keys off, which family a folds.
fn working(state: &ChatState) -> bool {
    state.session.server_working || state.session.external_working
}

/// `trackTranscriptLoading`: the stage restarts whenever a read starts, and clears when it ends.
fn track_transcript_loading(state: &mut ChatState, context: &ChatContext) {
    // `trackTranscriptLoading(state.view.kind === 'loading')` is a line of `publish`, and `publish`
    // only runs once the composer boot read has answered. Starting the run at `Event::Start` armed
    // the two stage one-shots before the TypeScript had any timer at all, so the host's very first
    // drain asked for a wake that should have been `null`.
    if !state.core.controller_started {
        return;
    }
    // `transcriptLoading = state.view.kind === 'loading' && !showNewSessionWelcome`: a draft
    // session greets instead of loading, so its stages never start.
    let loading = state.session.server_status.as_str() == "loading"
        && state.session.available_agents.is_none();
    if loading == state.extras.loading_started_at_ms.is_some() {
        return;
    }
    state.extras.loading_stage = LOADING_STAGE_BLANK.to_string();
    state.extras.loading_started_at_ms = loading.then_some(context.now_ms);
}

/// The two stage timers, which the host drives with a tick the way `tick()` drains the queue.
fn advance_loading_stage(state: &mut ChatState, context: &ChatContext) {
    let Some(started) = state.extras.loading_started_at_ms else {
        return;
    };
    let elapsed = context.now_ms - started;
    if elapsed >= crate::extras::welcome::LOADING_RETRY_DELAY_MS as f64 {
        state.extras.loading_stage = LOADING_STAGE_RETRY.to_string();
    } else if elapsed >= crate::extras::welcome::LOADING_INDICATOR_DELAY_MS as f64 {
        state.extras.loading_stage = LOADING_STAGE_INDICATOR.to_string();
    }
}

/// The hover read and the expanded sheet's read, both of which land on the same method.
fn settle_terminal_tail_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: Result<&Value, String>,
    now_ms: f64,
) -> Option<Vec<Effect>> {
    let tail = &mut state.extras.terminal_tail;
    if let Some(effects) = crate::extras::report::settle(tail, request_id, outcome.clone()) {
        return Some(effects);
    }
    if tail.hover_request == Some(request_id) {
        tail.hover_request = None;
        let rechecked = std::mem::take(&mut tail.rechecking);
        if state.session.is_native() {
            tail.tail = None;
            tail.tail_measured_during = None;
            tail.recheck_at_ms = None;
            return Some(Vec::new());
        }
        // Keep the last verdict; a failed read is "unknown", never "not ready".
        if let Ok(result) = outcome {
            tail.tail = Some(result.clone());
            tail.tail_measured_during = Some((
                state.session.server_working || state.session.external_working,
                state.session.prompt.is_some(),
            ));
        }
        terminal_tail::schedule_recheck(tail, now_ms, rechecked);
        return Some(Vec::new());
    }
    if tail.notice_request == Some(request_id) {
        tail.notice_request = None;
        match outcome {
            Ok(result) => tail.notice_tail = Some(result.clone()),
            Err(message) => {
                tail.notice_tail = None;
                tail.notice_error = Some(if message.is_empty() {
                    "The terminal screen could not be read.".to_string()
                } else {
                    message
                });
            }
        }
        tail.notice_loading = false;
        return Some(Vec::new());
    }
    None
}

/// The rows transcript search runs over, as the values its matcher reads.
fn transcript_items(state: &ChatState, context: &ChatContext) -> Vec<Value> {
    crate::transcript::rows(state, context)
        .into_iter()
        .map(|item| serde_json::to_value(item).unwrap_or(Value::Null))
        .collect()
}

/// Keeps family f's rows in the core's timer table, which is what the frame's `nextWakeMs` reads.
///
/// The fleet's once a second while any row's clock is moving, the two loading stages, the
/// subagent viewer's poll. The terminal activity's clock restarts with every
/// sample, so it is armed by `settle_activity_clock` instead. Each is a key, so re-arming is
/// idempotent and a surface that goes away cancels its own row.
fn arm_timers(state: &mut ChatState, context: &ChatContext) {
    let (_, _, fleet_ticking) = panels::project(state, context);
    // A running workflow card's agent clocks move on the same once-a-second republish.
    let fleet_ticking =
        fleet_ticking || crate::transcript::workflow_card::workflow_cards(state, context).1;
    let loading = state.extras.loading_started_at_ms;
    let poll = state.extras.subagent.poll_at_ms;
    let now = context.now_ms;
    let timers = &mut state.core.timers;

    interval(timers, FLEET_CLOCK, fleet_ticking, now, FLEET_CLOCK_TICK_MS);
    let armed_at = state.extras.loading_timers_armed_at_ms;
    let timers = &mut state.core.timers;
    match loading {
        // Armed once per run, not once per settle: `trackTranscriptLoading` calls `setTimeout`
        // once, and the indicator's own delay is 0 ms, so re-arming republished a wake the tick
        // that ran it had already deleted.
        Some(started) if armed_at != Some(started) => {
            deadline(
                timers,
                LOADING_INDICATOR,
                Some(started + crate::extras::welcome::LOADING_INDICATOR_DELAY_MS as f64),
                now,
            );
            deadline(
                timers,
                LOADING_RETRY,
                Some(started + crate::extras::welcome::LOADING_RETRY_DELAY_MS as f64),
                now,
            );
            state.extras.loading_timers_armed_at_ms = Some(started);
        }
        Some(_) => {}
        None => {
            timers.cancel(LOADING_INDICATOR);
            timers.cancel(LOADING_RETRY);
            state.extras.loading_timers_armed_at_ms = None;
        }
    }
    // Only a stage still ahead is armed: a deadline in the past would fire on every settle.
    let saved_copy = crate::extras::saved_copy::next_change_ms(state, now);
    deadline(&mut state.core.timers, SAVED_COPY_LINE, saved_copy, now);
    let backfill = state.extras.subagent.view.has_pending_backfill();
    let recheck = state.extras.terminal_tail.recheck_at_ms;
    let timers = &mut state.core.timers;
    deadline(timers, SUBAGENT_POLL, poll, now);
    deadline(timers, TERMINAL_TAIL_RECHECK, recheck, now);
    if backfill {
        timers.arm_once(SUBAGENT_BACKFILL, now, 0.0);
    } else {
        timers.cancel(SUBAGENT_BACKFILL);
    }
}

/// Family f's timer keys, namespaced so no other family can collide with them.
const FLEET_CLOCK: &str = "extras.fleetClock";
const ACTIVITY_CLOCK: &str = "extras.activityClock";
const LOADING_INDICATOR: &str = "extras.loadingIndicator";
const LOADING_RETRY: &str = "extras.loadingRetry";
const SUBAGENT_POLL: &str = "extras.subagentPoll";
/// The saved copy's line moving to its next stage (`extras::saved_copy`).
const SAVED_COPY_LINE: &str = "extras.savedCopyLine";
const TERMINAL_TAIL_RECHECK: &str = "extras.terminalTailRecheck";
/// The viewer's own `scheduleBackfill`, zero delay, separate from family b's because the two
/// projectors keep separate placeholder queues.
const SUBAGENT_BACKFILL: &str = "extras.subagentBackfill";

/// A repeating clock, armed while `live` and dropped when it stops.
fn interval(timers: &mut TimerTable, key: &str, live: bool, now_ms: f64, every_ms: f64) {
    if !live {
        timers.cancel(key);
    } else if !timers.is_armed(key) {
        timers.arm_interval(key, now_ms, every_ms);
    }
}

/// A one-shot at an absolute moment, dropped when the deadline goes away.
fn deadline(timers: &mut TimerTable, key: &str, at_ms: Option<f64>, now_ms: f64) {
    match at_ms {
        Some(at) => timers.arm(key, now_ms, (at - now_ms).max(0.0)),
        None => {
            timers.cancel(key);
        }
    }
}
