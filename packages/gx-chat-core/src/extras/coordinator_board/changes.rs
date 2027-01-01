//! A card's menu, and what happens when a card is moved, tagged or closed.

use super::*;

/// The `board_toggled` entries that name an open card rather than a group: `card:<row key>`.
pub const CARD_KEY_PREFIX: &str = "card:";

/// A card's menu from what it can do, in the order every renderer shows it.
///
/// CDXC:Coordinators 2026-11-06 DECISION:
/// User, on the card-actions page (Q1452 "shorter"): "keep in mind please we shouldn't move stuff
/// almost at all. coordinator should move it. and we should move with drag drop not picking option
/// in 'move' menu". The menu is Open (the thread or the link), Mention in chat, Tags, Mark done and
/// Remove (Restore under Removed), with no Move to: a card changes group only by a drag, and
/// rarely, since the coordinator places cards (`ghostex coordinator board move` stays its verb).
/// The same menu opens on a right-click, from the ⋯ that takes the age's place on a hovered card
/// (Q1454), and on a long press on the phone (Q1455).
pub(super) fn card_menu(row: &BoardRow, work: bool) -> Vec<BoardMenuItem> {
    let mut menu = Vec::new();
    if row.open.is_object() {
        menu.push(BoardMenuItem {
            label: row.open_label.clone(),
            icon: if row.open_thread.is_object() {
                "agent".to_string()
            } else {
                "external-link".to_string()
            },
            command: row.open.clone(),
            ..BoardMenuItem::default()
        });
    }
    // Copy reference and Reference in chat, the one pair of names every surface uses
    // (CDXC:SessionChat 2026-11-25 in transcript/item_references.rs).
    if !row.reference.is_empty() {
        menu.push(BoardMenuItem {
            label: "Copy reference".to_string(),
            icon: "hash".to_string(),
            command: json!({
                "type": "copyText",
                "text": if row.copied_reference.is_empty() { &row.reference } else { &row.copied_reference },
            }),
            ..BoardMenuItem::default()
        });
        menu.push(BoardMenuItem {
            label: "Reference in chat".to_string(),
            icon: "quote".to_string(),
            command: json!({"type": "insertBoardReference", "reference": row.reference}),
            ..BoardMenuItem::default()
        });
    }
    if row.set_tag.is_object() {
        menu.push(BoardMenuItem {
            label: "Tag As".to_string(),
            icon: "tag".to_string(),
            submenu: "tags".to_string(),
            ..BoardMenuItem::default()
        });
    }
    if row.done.is_object() {
        menu.push(BoardMenuItem {
            // The session menus' one name for a thread (sidebar_menu/layout.rs); a link card is no
            // thread.
            label: if row.open_thread.is_object() {
                "Mark Thread Done"
            } else {
                "Mark Done"
            }
            .to_string(),
            icon: "circle-check".to_string(),
            command: row.done.clone(),
            ..BoardMenuItem::default()
        });
    }
    if row.remove.is_object() {
        menu.push(BoardMenuItem {
            label: if work { "Drop" } else { "Remove from board" }.to_string(),
            icon: "trash".to_string(),
            command: row.remove.clone(),
            destructive: true,
            ..BoardMenuItem::default()
        });
    }
    if row.restore.is_object() {
        menu.push(BoardMenuItem {
            label: if work { "Restore" } else { "Restore to board" }.to_string(),
            icon: "arrow-back-up".to_string(),
            command: row.restore.clone(),
            ..BoardMenuItem::default()
        });
    }
    menu
}

/// `coordinatorBoardChange {op, item | threadServerId, threadProjectId, threadSessionId}`: a row
/// moved to Removed (`drop`) or restored, marked done (a thread's is its resolve), dragged to
/// another group (`move` with `group`; onto Done or Removed it is those) or tagged (`tag`, "" to
/// clear), asked of gxserver for this coordinator's board. The
/// board itself changes when the next frame brings it.
pub fn change(
    state: &mut ChatState,
    params: &serde_json::Map<String, Value>,
    request_id: u64,
) -> Option<crate::effect::Effect> {
    let group = params
        .get("group")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A drag onto Done marks the card done, onto Removed removes it.
    let op = match (params.get("op").and_then(Value::as_str)?, group) {
        ("move", "") => return None,
        ("move", "done") => "done",
        ("move", "removed") => "drop",
        (op, _) => op,
    };
    if !matches!(op, "drop" | "restore" | "done" | "move" | "tag") {
        return None;
    }
    let thread = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    // A thread's Done is its resolve, as the sidebar's Mark Thread Done and `ghostex coordinator
    // board done` do it: gxserver resolves it (server/src/server/route_http/sessions.rs
    // `board_card_resolves_thread`). A thread on another computer is done from its own sidebar.
    let resolves = op == "done" && !params.contains_key("item");
    if resolves && (!thread("threadServerId").is_empty() || thread("threadSessionId").is_empty()) {
        return None;
    }
    let mut body = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        "op": op,
    });
    if resolves {
        body["resolve"] = json!(true);
    }
    if op == "move" {
        body["group"] = json!(group);
    }
    if op == "tag" {
        body["tag"] = json!(params
            .get("tag")
            .and_then(Value::as_str)
            .unwrap_or_default());
    }
    for key in [
        "item",
        "threadServerId",
        "threadProjectId",
        "threadSessionId",
    ] {
        if let Some(value) = params.get(key).filter(|value| value.is_string()) {
            body[key] = value.clone();
        }
    }
    state
        .extras
        .panels
        .board_change_requests
        .insert(request_id, crate::state::PendingBoardChange::Generic);
    Some(crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(body),
    })
}

/// Takes the answer to [`change`] (and other `CoordinatorBoard` optimistic mutations): on `Ok`,
/// marks in-flight snooze/unsnooze entries settled (holding until server agrees); on `Err`, rolls
/// back the exact optimistic mutation, restores typed suggestion reply text via `workReplyFailed`,
/// and toasts a short clear error. `None` when `request_id` is not a board change.
///
/// CDXC:SessionChat 2026-12-08 WHY: a refused board change (a status's Seen, a row's Done) showed twice, as this toast and as the chat box's Failed card, because the action awaited the call and its refusal also landed on the chat box's error. The toast owns it, so the refusal is claimed (AGENTS.md "Show each thing once").
pub fn settle_change(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<crate::effect::Effect>> {
    let (status, queued) = match state.extras.panels.board_change_requests.get(&request_id)? {
        crate::state::PendingBoardChange::MarkNoteSeen { id_lower, .. } => {
            (Some(id_lower.clone()), false)
        }
        crate::state::PendingBoardChange::AnswerSuggestion { key, queued, .. } => (
            (key.strip_prefix("status-note:")).map(str::to_ascii_lowercase),
            *queued,
        ),
        _ => (None, false),
    };
    let mut effects = settle_one(state, context, request_id, answer.clone())?;
    if let Some(status) = status {
        if let Ok(result) = answer {
            crate::extras::suggestion_queue::take_queue(state, &status, queued, result);
        }
        effects.extend(crate::extras::inbox_statuses::next_note_calls(state));
    }
    Some(effects)
}

fn settle_one(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<crate::effect::Effect>> {
    let pending = state
        .extras
        .panels
        .board_change_requests
        .remove(&request_id)?;
    if let Ok(result) = answer {
        match pending {
            crate::state::PendingBoardChange::WithdrawPage { id_lower, .. } => {
                if let Some(entry) = state
                    .extras
                    .panels
                    .pending_page_withdrawals
                    .get_mut(&id_lower)
                {
                    if let Some(until) = result.get("undoUntilMs").and_then(Value::as_i64) {
                        entry.undo_until_ms = until;
                    }
                    if let Some(tok) = result.get("undoToken").and_then(Value::as_str) {
                        entry.undo_token = Some(tok.to_string());
                    }
                }
                state.core.request_publish();
            }
            crate::state::PendingBoardChange::RequestPageChanges { id_lower, .. } => {
                if let Some(entry) = state.extras.panels.pending_page_updates.get_mut(&id_lower) {
                    if let Some(t) = result.get("targetTitle").and_then(Value::as_str) {
                        entry.target_title = t.to_string();
                    }
                    if let Some(s) = result.get("targetState").and_then(Value::as_str) {
                        entry.target_state = s.to_string();
                    }
                    entry.computer_name = result
                        .get("computerName")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    if let Some(ms) = result.get("requestedAtMs").and_then(Value::as_i64) {
                        entry.requested_at_ms = ms;
                    }
                }
                state.core.request_publish();
            }
            crate::state::PendingBoardChange::SnoozeWorkAsk { key, .. }
            | crate::state::PendingBoardChange::UnsnoozeWorkAsk { key, .. } => {
                let updated_owner =
                    if let Some(entry) = state.extras.panels.work_snoozed.get_mut(&key) {
                        if entry.op_id == request_id {
                            entry.in_flight = false;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                if !updated_owner {
                    // Superseded by a newer overlapping Snooze/Unsnooze on the same key: mark the
                    // captured `previous` entry completed so if the newer op fails and rolls back
                    // to us, we don't restore a stale `in_flight = true`.
                    for pending_other in state.extras.panels.board_change_requests.values_mut() {
                        match pending_other {
                            crate::state::PendingBoardChange::SnoozeWorkAsk {
                                key: other_key,
                                previous: Some(prev),
                            }
                            | crate::state::PendingBoardChange::UnsnoozeWorkAsk {
                                key: other_key,
                                previous: Some(prev),
                            } if other_key == &key && prev.op_id == request_id => {
                                prev.in_flight = false;
                            }
                            _ => {}
                        }
                    }
                }
            }
            crate::state::PendingBoardChange::AnswerSuggestion {
                bubble: Some(bubble),
                ..
            } => crate::session::sends::settle_card_reply(state, &bubble, Ok(result)),
            crate::state::PendingBoardChange::RecentReply { thread, bubble, .. } => {
                return Some(super::super::recent_menu::sent(
                    state, context, result, &thread, bubble,
                ));
            }
            crate::state::PendingBoardChange::TakeBack { id, undo } => {
                let panels = &mut state.extras.panels;
                if !undo
                    && crate::extras::inbox_catch_up::taken_back(&mut panels.inbox_catch_up, &id)
                {
                    panels.taken_back_notice = None;
                }
                if let Some(notice) = &mut panels.taken_back_notice {
                    notice.done |= notice.toast_id == request_id;
                }
                state.core.request_publish();
            }
            _ => {}
        }
        return Some(Vec::new());
    }
    let err_msg = answer.err().unwrap_or_default();
    state.core.claim_refusal();
    let mut effects = Vec::new();
    let mut err_msg = err_msg;
    let prefix = match pending {
        crate::state::PendingBoardChange::TakeBack { undo, .. } => {
            state.extras.panels.taken_back_notice = None;
            state.core.request_publish();
            if super::super::page_menu::is_older_computer(&err_msg) {
                err_msg = "Update Ghostex on that computer first.".to_string();
            }
            if undo {
                "Answer not put back"
            } else {
                "Answer not taken back"
            }
        }
        crate::state::PendingBoardChange::RecentReply {
            key,
            words,
            change,
            bubble,
            ..
        } => {
            return Some(super::super::recent_menu::not_sent(
                state,
                bubble.as_deref(),
                (&key, &words, change),
                &err_msg,
            ));
        }
        crate::state::PendingBoardChange::Generic => "Board not changed",
        crate::state::PendingBoardChange::RateSuggestion { id_lower, previous } => {
            crate::extras::suggestion_rating::failed(state, &id_lower, previous);
            state.core.request_publish();
            "Rating not saved"
        }
        crate::state::PendingBoardChange::Approve => "The agent was not told",
        crate::state::PendingBoardChange::UndoApprove => "Approval not undone",
        // Only the row's dimming, which holds here anyway.
        crate::state::PendingBoardChange::ReviewOpened => return Some(Vec::new()),
        crate::state::PendingBoardChange::MarkNoteSeen {
            key,
            id_lower,
            seen,
            previous_answer,
            previous_version,
            was_reopening,
        } => {
            let panels = &mut state.extras.panels;
            match previous_answer {
                Some(prev) => {
                    panels.board_answers.insert(key.clone(), prev);
                }
                None => {
                    panels.board_answers.remove(&key);
                }
            }
            match previous_version {
                Some(ver) => {
                    panels.board_answer_versions.insert(key, ver);
                }
                None => {
                    panels.board_answer_versions.remove(&key);
                }
            }
            if was_reopening {
                panels.status_note_reopening.insert(id_lower);
            } else {
                panels.status_note_reopening.remove(&id_lower);
            }
            state.core.request_publish();
            if seen {
                "Not marked seen"
            } else {
                "Not marked unread"
            }
        }
        crate::state::PendingBoardChange::AnswerSuggestion {
            key,
            previous_answer,
            previous_version,
            reply_text,
            bubble,
            queued,
        } => {
            if let Some(bubble) = bubble {
                crate::session::sends::settle_card_reply(state, &bubble, Err(()));
            }
            let panels = &mut state.extras.panels;
            match previous_answer {
                Some(prev) => {
                    panels.board_answers.insert(key.clone(), prev);
                }
                None => {
                    panels.board_answers.remove(&key);
                }
            }
            match previous_version {
                Some(ver) => {
                    panels.board_answer_versions.insert(key.clone(), ver);
                }
                None => {
                    panels.board_answer_versions.remove(&key);
                }
            }
            state.core.request_publish();
            let what = if queued {
                "Not queued"
            } else {
                "Reply not sent"
            };
            let toast_msg = crate::session::error_card::failure_toast_message(what, &err_msg);
            effects.push(crate::effect::Effect::Toast {
                level: "error".to_string(),
                message: toast_msg.clone(),
            });
            if let Some(words) = reply_text {
                let key = match queued {
                    true => crate::extras::suggestion_queue::comment_key(&key),
                    false => key,
                };
                effects.push(reply_failed(&key, &words, &toast_msg));
            }
            return Some(effects);
        }
        crate::state::PendingBoardChange::ReopenTodo {
            key,
            previous_answer,
            previous_version,
        } => {
            let panels = &mut state.extras.panels;
            match previous_answer {
                Some(prev) => {
                    panels.board_answers.insert(key.clone(), prev);
                }
                None => {
                    panels.board_answers.remove(&key);
                }
            }
            match previous_version {
                Some(ver) => {
                    panels.board_answer_versions.insert(key, ver);
                }
                None => {
                    panels.board_answer_versions.remove(&key);
                }
            }
            state.core.request_publish();
            "Not reopened"
        }
        crate::state::PendingBoardChange::SnoozeWorkAsk { key, previous } => {
            let panels = &mut state.extras.panels;
            if panels
                .work_snoozed
                .get(&key)
                .is_some_and(|entry| entry.op_id == request_id)
            {
                match previous {
                    Some(prev) => {
                        panels.work_snoozed.insert(key, prev);
                    }
                    None => {
                        panels.work_snoozed.remove(&key);
                    }
                }
                state.core.request_publish();
                "Not snoozed"
            } else {
                // Superseded by a newer overlapping op on the same key: chain our `previous` into
                // whichever pending op captured us so rolling that newer op back never restores
                // our failed entry.
                for pending_other in panels.board_change_requests.values_mut() {
                    match pending_other {
                        crate::state::PendingBoardChange::SnoozeWorkAsk {
                            key: other_key,
                            previous: slot,
                        }
                        | crate::state::PendingBoardChange::UnsnoozeWorkAsk {
                            key: other_key,
                            previous: slot,
                        } if other_key == &key
                            && slot.as_ref().is_some_and(|prev| prev.op_id == request_id) =>
                        {
                            *slot = previous.clone();
                        }
                        _ => {}
                    }
                }
                return Some(Vec::new());
            }
        }
        crate::state::PendingBoardChange::UnsnoozeWorkAsk { key, previous } => {
            let panels = &mut state.extras.panels;
            if panels
                .work_snoozed
                .get(&key)
                .is_some_and(|entry| entry.op_id == request_id)
            {
                match previous {
                    Some(prev) => {
                        panels.work_snoozed.insert(key, prev);
                    }
                    None => {
                        panels.work_snoozed.remove(&key);
                    }
                }
                state.core.request_publish();
                "Not unsnoozed"
            } else {
                for pending_other in panels.board_change_requests.values_mut() {
                    match pending_other {
                        crate::state::PendingBoardChange::SnoozeWorkAsk {
                            key: other_key,
                            previous: slot,
                        }
                        | crate::state::PendingBoardChange::UnsnoozeWorkAsk {
                            key: other_key,
                            previous: slot,
                        } if other_key == &key
                            && slot.as_ref().is_some_and(|prev| prev.op_id == request_id) =>
                        {
                            *slot = previous.clone();
                        }
                        _ => {}
                    }
                }
                return Some(Vec::new());
            }
        }
        crate::state::PendingBoardChange::BeingBuiltDrop { id } => {
            state.extras.panels.being_built.dropped.remove(&id);
            state.core.request_publish();
            "Not dropped"
        }
        crate::state::PendingBoardChange::WithdrawPage { id_lower, previous } => {
            match previous {
                Some(prev) => {
                    state
                        .extras
                        .panels
                        .pending_page_withdrawals
                        .insert(id_lower, prev);
                }
                None => {
                    state
                        .extras
                        .panels
                        .pending_page_withdrawals
                        .remove(&id_lower);
                }
            }
            state.core.request_publish();
            "Page not withdrawn"
        }
        crate::state::PendingBoardChange::UndoWithdrawPage { id_lower, previous } => {
            if let Some(prev) = previous {
                state
                    .extras
                    .panels
                    .pending_page_withdrawals
                    .insert(id_lower, prev);
            }
            state.core.request_publish();
            "Could not undo withdrawal"
        }
        crate::state::PendingBoardChange::RequestPageChanges { id_lower, previous } => {
            match previous {
                Some(prev) => {
                    state
                        .extras
                        .panels
                        .pending_page_updates
                        .insert(id_lower, prev);
                }
                None => {
                    state.extras.panels.pending_page_updates.remove(&id_lower);
                }
            }
            state.core.request_publish();
            "Change request not sent"
        }
    };
    effects.push(crate::effect::Effect::Toast {
        level: "error".to_string(),
        message: crate::session::error_card::failure_toast_message(prefix, &err_msg),
    });
    Some(effects)
}
