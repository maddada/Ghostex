//! What a row of the Inbox does: the answers, Seen, Dismiss, Snooze and Mark as unread of the work
//! asks, the to-dos, the statuses, the pings and the approvals of a coordinator's threads.
//!
//! CDXC:Inbox 2026-12-27 WHY:
//! gxserver runs these for the Inbox of every project on a chat with no window
//! (`crate::headless::inbox_turn`), and nothing else of a chat. They stand apart from
//! [`crate::extras::actions`] because one `match` of everything a window can press made gxserver
//! carry the code of all of it.

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::effect::Effect;
use crate::extras::actions::{
    approved_label, flag, quiet_undo_ms, snooze_refused, snooze_work_ask, text,
};
use crate::state::{ChatContext, ChatState};
use crate::wire::RpcOutcome;

/// Runs `action` when it is one of these.
pub(super) fn press(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
    mut next_request_id: &mut dyn FnMut() -> u64,
) -> Vec<Effect> {
    match action.kind {
        // A work ask snoozed from its card: out of the dock and the counts until its end
        // (server/src/coordinators/work.rs `snooze`).
        ActionKind::SnoozeWorkAsk => {
            let length = SnoozeFor::from_params(&action.params).unwrap_or(SnoozeFor::Hours(1));
            let request_id = next_request_id();
            snooze_work_ask(
                state,
                context,
                text(action, "key"),
                text(action, "item"),
                text(action, "ask"),
                length,
                request_id,
            )
            .into_iter()
            .collect()
        }
        // A snoozed work ask back under Needs you now, from the dock's Snoozed row
        // (server/src/coordinators/work.rs `unsnooze`). Holds until server confirms (no fixed
        // timer) and rolls back cleanly on RPC failure.
        ActionKind::UnsnoozeWorkAsk => {
            crate::extras::actions::unsnooze_work_ask(state, action, next_request_id())
                .into_iter()
                .collect()
        }
        // The Inbox's Statuses section: fold it, unfold it, show all or the first few, answer one.
        ActionKind::InboxStatuses => crate::extras::inbox_statuses::handle(
            state,
            context,
            &action.params,
            &mut next_request_id,
        ),
        // The Inbox's Pings header: fold it, Snooze all, Mark all read (inbox_pings.rs).
        ActionKind::InboxPings => {
            crate::extras::inbox_pings::handle(state, context, &action.params, &mut next_request_id)
        }
        // Seen on a page, Dismiss on a to-do, and Clear Inbox for all of them at once: each
        // leaves the Inbox as its own Dismiss would (the agent hears of it with its next message).
        // The bulk presses (Clear Inbox, the Statuses' Mark all read: `undo: true`) and one row's
        // Seen or Dismiss (`inbox_undo`) are kept for an Undo toast (`MarkAllReadUndo`,
        // work_cards/dock.rs `undoToast`); both also come back from Recent's Mark as unread
        // (`MarkInboxUnread`).
        //
        // CDXC:Coordinators 2026-12-28 DECISION:
        // User: "While I'm in the inbox and I do an action ... I should see a toast for 5 seconds
        // so I can undo what I just did ... Undo is very important to me." A single row's Seen or
        // Dismiss has the toast too. Supersedes the 2026-12-08 "no need for this one".
        ActionKind::MarkAllInboxRead => {
            let list = |key: &str| -> Vec<String> {
                action
                    .param(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            };
            let page_ids = list("pageIds");
            let todo_tags = list("todoTags");
            // To-do style statuses (`S3`, extras/inbox_statuses.rs); an older renderer sends none.
            let status_ids = list("statusIds");
            // Pings' Mark all as read and Mark everything as read (extras/inbox_pings.rs).
            let ping_keys = list("pingKeys");
            if page_ids.is_empty()
                && todo_tags.is_empty()
                && status_ids.is_empty()
                && ping_keys.is_empty()
            {
                return Vec::new();
            }
            let refs: Vec<&str> = page_ids.iter().map(String::as_str).collect();
            // Review's Approve and Approve all (extras/inbox_review.rs).
            let approve = flag(action, "approve");
            let (mut effects, pages) = if approve {
                crate::questions::later::mark_approved(state, &refs)
            } else {
                crate::questions::later::mark_seen(state, &refs)
            };
            let mut cleared_tags = Vec::new();
            for tag in &todo_tags {
                let mut params = serde_json::Map::new();
                params.insert("op".to_string(), json!("cancel"));
                params.insert("key".to_string(), json!(format!("needs-you:{tag}")));
                params.insert("item".to_string(), json!(tag));
                params.insert("label".to_string(), json!("Dismissed"));
                if let Some(effect) =
                    crate::extras::coordinator_board::answer(state, &params, next_request_id())
                {
                    effects.push(effect);
                    cleared_tags.push(tag.clone());
                }
            }
            let mut seen_statuses = Vec::new();
            for id in &status_ids {
                let request_id = next_request_id();
                let sent = if approve {
                    crate::extras::inbox_statuses::mark_note_approved(state, id, request_id)
                } else {
                    crate::extras::inbox_statuses::mark_note_seen(state, id, true, request_id)
                };
                effects.extend(sent);
                // One whose call before is still on its way sends its own after that.
                let requests = &state.extras.panels.board_change_requests;
                if requests.contains_key(&request_id) {
                    seen_statuses.push(id.clone());
                }
            }
            let (ping_effects, read_pings) = if ping_keys.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                crate::extras::inbox_pings::mark_keys_read(state, ping_keys, next_request_id())
            };
            effects.extend(ping_effects);
            let approved: Vec<String> = pages
                .iter()
                .map(|(id, _)| id.clone())
                .chain(seen_statuses.iter().cloned())
                .collect();
            let approval = if approve && !approved.is_empty() {
                let (effect, approval) = crate::extras::inbox_review::approve(
                    state,
                    context,
                    &approved,
                    next_request_id(),
                );
                effects.push(effect);
                approval
            } else {
                String::new()
            };
            if (pages.is_empty()
                && cleared_tags.is_empty()
                && seen_statuses.is_empty()
                && read_pings.is_empty())
                || !(flag(action, "undo")
                    || action.param(crate::extras::inbox_undo::PARAM).is_some())
                || (approve && crate::extras::inbox_review::undo_ms(context) == 0)
            {
                return effects;
            }
            // Suggestions' Dismiss all.
            let only_suggestions = pages.is_empty()
                && cleared_tags.is_empty()
                && read_pings.is_empty()
                && crate::extras::inbox_statuses::all_suggestions(state, &seen_statuses);
            let label = if approve {
                approved_label(approved.len())
            } else if only_suggestions {
                format!("Dismissed {}", seen_statuses.len())
            } else {
                undo_label(
                    pages.len() + seen_statuses.len(),
                    cleared_tags.len(),
                    read_pings.len(),
                )
            };
            state.extras.panels.last_mark_all_read = Some(crate::state::MarkAllReadUndo {
                id: next_request_id(),
                pages,
                todo_tags: cleared_tags,
                status_ids: seen_statuses,
                ping_keys: read_pings,
                approval,
                label,
                expires_at_ms: context.now_millis()
                    + if approve {
                        crate::extras::inbox_review::undo_ms(context)
                    } else {
                        quiet_undo_ms(context)
                    },
            });
            state.core.request_publish();
            effects
        }
        // Recent's Mark as unread (`markUnread` on its row, extras/recent_answers.rs): the row goes
        // back to the section it came from, unread, on every client.
        ActionKind::MarkInboxUnread => {
            // With a length it is Ask again later (extras/recent_menu.rs): it comes back then.
            let later = SnoozeFor::from_params(&action.params);
            if let Some(Err(message)) = later.map(|length| length.ends_at(context.now_millis())) {
                return vec![snooze_refused(message)];
            }
            let mut effects = Vec::new();
            let page_id = text(action, "pageId").trim().to_string();
            if !page_id.is_empty() {
                effects.extend(crate::questions::later::mark_unread(state, &page_id));
            }
            let row = Some(text(action, "snoozeId")).filter(|id| !id.is_empty());
            if let Some((id, length)) = row.zip(later) {
                effects.extend(crate::questions::later::snooze_at(
                    state,
                    id,
                    length,
                    context.now_millis(),
                ));
            }
            let status_id = text(action, "statusId").trim().to_string();
            if !status_id.is_empty() {
                effects.extend(crate::extras::inbox_statuses::mark_note_seen(
                    state,
                    &status_id,
                    false,
                    next_request_id(),
                ));
            }
            let tag = text(action, "todoTag").trim().to_string();
            if !tag.is_empty() {
                effects.push(crate::extras::needs_you::reopen(
                    state,
                    &tag,
                    later,
                    context.now_millis(),
                    next_request_id(),
                ));
            }
            effects
        }
        ActionKind::CoordinatorBoardAnswer => {
            let sent =
                crate::extras::coordinator_board::answer(state, &action.params, next_request_id());
            crate::extras::coordinator_board::draw_answers(state, context);
            sent.into_iter().collect()
        }
        ActionKind::AnswerRelayedApproval => {
            crate::extras::relayed_approvals::answer(state, action, context, next_request_id())
                .into_iter()
                .collect()
        }
        ActionKind::DismissThreadCard => {
            crate::extras::relayed_approvals::dismiss(state, action, next_request_id())
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// [`crate::extras::handle`] for these alone.
pub(crate) fn handle(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Vec<Effect> {
    with_ids(state, |state, next| press(state, action, context, next))
}

/// The answer to a call one of these made, or `None` when `request_id` is not theirs.
pub(super) fn settle_rpc(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
    context: &ChatContext,
    next_request_id: &mut dyn FnMut() -> u64,
) -> Option<Vec<Effect>> {
    let answer = || match outcome {
        RpcOutcome::Ok { result } => Ok(result),
        RpcOutcome::Err { message, .. } => Err(message.clone()),
    };
    if let Some(effects) =
        crate::extras::coordinator_board::wait_out_answer(state, request_id, outcome, context)
    {
        return Some(effects);
    }
    if let Some(effects) = crate::extras::coordinator_board::settle_answer(
        state,
        request_id,
        answer(),
        next_request_id(),
    ) {
        crate::extras::coordinator_board::draw_answers(state, context);
        return Some(effects);
    }
    // Nothing more to say for a snoozed wait: the row's own snooze says how it went.
    if crate::extras::row_snooze::settle(state, request_id, answer().is_err()) {
        return Some(Vec::new());
    }
    crate::extras::inbox_pings::settle(state, request_id, answer())
        .or_else(|| {
            crate::extras::coordinator_board::settle_change(state, context, request_id, answer())
        })
        .or_else(|| crate::extras::relayed_approvals::settle(state, request_id, answer()))
}

/// [`crate::extras::settle`] for these alone: the answer to their call, if this turn brought one,
/// then what every turn puts in line.
pub(crate) fn settle(
    state: &mut ChatState,
    answered: Option<(u64, &RpcOutcome)>,
    context: &ChatContext,
) -> Vec<Effect> {
    let effects = answered
        .and_then(|(request_id, outcome)| {
            with_ids(state, |state, next| {
                settle_rpc(state, request_id, outcome, context, next)
            })
        })
        .unwrap_or_default();
    crate::extras::settle::reconcile_inbox_optimistic(state);
    crate::extras::dock_approvals::settle(state, context);
    effects
}

/// Runs `work` with ids from the core's one allocator (see [`crate::extras::actions::handle`]).
fn with_ids<T>(
    state: &mut ChatState,
    work: impl FnOnce(&mut ChatState, &mut dyn FnMut() -> u64) -> T,
) -> T {
    let mut next = state.core.next_request_id;
    let done = work(state, &mut || {
        next += 1;
        next
    });
    state.core.next_request_id = next;
    done
}

/// What the Undo toast says for a press that cleared `pages` statuses (pages that ask nothing and
/// to-do style statuses), `todos` to-dos and marked `pings` pings read: "Marked 1 status seen",
/// "Marked 3 pings read", "Marked 2 statuses seen and 1 to-do dismissed".
fn undo_label(pages: usize, todos: usize, pings: usize) -> String {
    // Finished's Mark seen, the usual press: "Marked 5 seen".
    if todos == 0 && pings == 0 && pages > 0 {
        return format!("Marked {pages} seen");
    }
    let count = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let pages = (pages > 0).then(|| format!("{} seen", count(pages, "status", "statuses")));
    let todos = (todos > 0).then(|| format!("{} dismissed", count(todos, "to-do", "to-dos")));
    let pings = (pings > 0).then(|| format!("{} read", count(pings, "ping", "pings")));
    let parts: Vec<String> = [pings, pages, todos].into_iter().flatten().collect();
    match parts.as_slice() {
        [] => String::new(),
        [one] => format!("Marked {one}"),
        [first, second] => format!("Marked {first} and {second}"),
        [first, rest @ .., last] => format!("Marked {first}, {} and {last}", rest.join(", ")),
    }
}
