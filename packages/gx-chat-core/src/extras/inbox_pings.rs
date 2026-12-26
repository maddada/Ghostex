//! The Inbox's Pings header: the asks at the top of the open Inbox get a header of their own, as
//! Statuses has, that folds them and, while they show, carries Snooze all and Mark all read.
//!
//! Snooze all runs every ping's own Snooze for the length picked (the dock's `snooze_choices`,
//! or an end picked in Custom…), so each one moves to Snoozed exactly as a single Snooze moves
//! it and comes back with its own Unsnooze. A ping with no Snooze of its own (an approval the agent
//! waits on, a sign-in or other wait of a thread, a line of work's Done, a blocked line of work)
//! stays where it is.
//!
//! Dismiss all, under Mark all as read, is `inbox_dismiss_all`.
//!
//! Mark all as read (the double-check button on the header) marks every ping read: it stays in Pings with its answers and reminders, loses
//! its unread look (the bright title) and leaves the count, so the Inbox's pink number
//! (`pingCount`, and the Board pill's on a coordinator) and the sidebar's pink dot
//! (gxserver's `pendingQuestionCount`) go to zero; a ping that arrives later counts and stands
//! out. Nothing is answered, dismissed or snoozed and the agent hears nothing, so no question can
//! be lost to it. gxserver keeps the read pings per session (`pingsRead`,
//! server/src/session_chat_open_questions.rs `set_pings_read`, which also counts the dot again)
//! and sends them in the chat's frames (`readPingKeys`), so the computer, the web build and the
//! phone agree; against an older gxserver the mark holds on this client for as long as the app
//! runs, and that gxserver's dot keeps counting. It keeps an Undo toast like the statuses' Mark all
//! as read (extras/actions.rs `MarkAllInboxRead` with `pingKeys`): Undo takes the keys off this
//! client's marks at once, hides gxserver's copy of them here (`unread`) and sends `pingsUnread`.
//!
//! CDXC:Coordinators 2026-12-12 DECISION:
//! User (Mark all as read in the Inbox page, Q1364 to Q1367): "we need to always have a button to
//! mark all as read for each of the sections, with an undo button, on the phone and on the PC";
//! "I want to be able to mark all as read without having to click the three dots". A double-check
//! icon button with the tooltip "Mark all as read" sits left of the ⋯ on Suggestions and Finished
//! while something there is unread, folded or not. Pings is the exception (same day, of its header:
//! "let's move mark all as read under the 3 dots for the pings area main bar cuz it's rare someone
//! would do mark all as read on pings"): there Mark all as read sits in the ⋯ under Snooze all,
//! shown while the pings are unfolded. Every bulk
//! mark keeps an 8 second Undo toast, Pings included: "make sure we have undo for all of these
//! please and make sure doing undo is fast". Supersedes, for Mark all read only, the 2026-12-10
//! rule that put it under the ⋯ on Suggestions and Finished; Snooze all stays in the ⋯. Since
//! 2026-12-26 only Finished has the button and Suggestions has it in the ⋯ again (CDXC:Inbox on
//! `clear_button` in apps/desktop/src/app/native_inbox/parts.rs).
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User (Q779, "Clear the count"): Mark all read in the Pings header also clears the pink ping
//! number and the sidebar dot, like email. Read pings stay listed, dimmed; opening or answering one
//! works as before. Supersedes the same day's rule that read pings kept counting.
//!
//! CDXC:Coordinators 2026-12-07 DECISION:
//! User, on the Inbox: Snooze all options page: Snooze all goes "beside" Mark all read in the Pings
//! section header (Q "Where should Snooze all go?", A), and afterwards the pings "just move to
//! Snoozed" with no "Snoozed N · Undo" line, each coming back with its own Unsnooze (B, "quiet").
//! Their note: "there's no mark all read for pings but lets add it, show it when it's expanded only
//! same with snooze all". Both buttons show only while Pings is unfolded. The header has no count
//! of its own: the Inbox bar already says how many pings there are (show each thing once).
//! Where Mark all read sits and when it shows is superseded by the 2026-12-12 decision below.
//! SEE-ALSO: apps/desktop/src/app/native_chat/inbox_pings.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/InboxPings.tsx (the phone).

use std::collections::BTreeSet;

use ghostex_gx_protocol::snooze::SnoozeFor;
use serde_json::{json, Map, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// What this chat did to the Pings header: folded, and the pings marked read here before
/// gxserver's frame says so (`read`, with the calls in flight in `read_requests`). Kept per chat
/// for as long as the app runs, as the Statuses fold is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingsState {
    pub folded: bool,
    pub read: BTreeSet<String>,
    /// Pings an Undo made unread again here before gxserver's frame drops them from its list.
    pub unread: BTreeSet<String>,
    /// Latest `request_id` owning each key's optimistic `read` / `unread` mark, so a superseded
    /// older request failing later never rolls back a newer operation's mark.
    pub key_owners: std::collections::BTreeMap<String, u64>,
    /// In-flight `pingsRead` / `pingsUnread` RPCs mapped to `(is_mark_read, keys)` for rollback
    /// on genuine server/network failure (while staying silent on older daemons that do not know
    /// the kind).
    pub read_requests: std::collections::BTreeMap<u64, (bool, Vec<String>)>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The pings marked read: gxserver's list with this client's marks on top, less the ones an Undo
/// made unread again.
pub(crate) fn read_keys(state: &ChatState) -> BTreeSet<String> {
    let panel = &state.extras.panels.inbox_pings;
    state
        .session
        .read_ping_keys
        .iter()
        .chain(panel.read.iter())
        .filter(|key| !panel.unread.contains(*key))
        .cloned()
        .collect()
}

/// Every unread ping's key, the copies grouped under them included: what Mark all as read and
/// Mark everything as read mark (`mark_read` already applied to `rows`).
pub(crate) fn unread_keys(rows: &[Value]) -> Vec<String> {
    let unread_rows: Vec<Value> = rows
        .iter()
        // What only the user may allow stays until it is answered.
        .filter(|row| row["unread"] == true && text(row, "kind") != super::owner_asks::KIND)
        .cloned()
        .collect();
    with_duplicates(&unread_rows)
        .map(|row| text(row, "key").to_string())
        .filter(|key| !key.is_empty())
        .collect()
}

/// A row and the copies grouped under it (`work_cards::group_duplicate_rows`).
fn with_duplicates(rows: &[Value]) -> impl Iterator<Item = &Value> {
    rows.iter().flat_map(|row| {
        std::iter::once(row).chain(row["duplicates"].as_array().into_iter().flatten())
    })
}

/// Marks the rows read before the dock goes out: `unread` false on every ping marked read, so
/// every renderer draws its title as an opened row's.
pub fn mark_read(state: &ChatState, rows: &mut [Value]) {
    let read = read_keys(state);
    if read.is_empty() {
        return;
    }
    for row in rows.iter_mut() {
        if read.contains(text(row, "key")) {
            row["unread"] = json!(false);
        }
    }
}

/// The Inbox's pink number on a chat with no board: the pings that need the user, not opened and
/// not marked read (a read ping's key, or every key of a grouped row, is in [`read_keys`]).
pub fn unread_count(state: &ChatState, rows: &[Value]) -> usize {
    let read = read_keys(state);
    rows.iter()
        .filter(|row| row["needs"] == true && row["opened"] != true)
        .filter(|row| !read.contains(text(row, "key")))
        .count()
}

/// The Pings header: `{label, folded, toggle, snoozeAll, markAllRead, dismissAll}`, `null` with no
/// ping. `dismissAll` is `{label, hint, command}`, `null` when no ping has a Dismiss (`inbox_dismiss_all`).
/// `snoozeAll` is `{label, heading, choices: [{label, command}]}`, `null` when no ping can be
/// snoozed; `markAllRead` is `{label, hint, command}`, `null` when every ping is already read, a row of
/// the header's ⋯ under Snooze all.
pub fn section(state: &ChatState, rows: &[Value]) -> Value {
    if rows.is_empty() {
        return Value::Null;
    }
    let folded = state.extras.panels.inbox_pings.folded;
    let snoozable = with_duplicates(rows)
        .filter(|row| {
            row["snooze"]
                .as_array()
                .is_some_and(|choices| !choices.is_empty())
        })
        .count();
    let snooze_all = if snoozable == 0 {
        Value::Null
    } else {
        json!({
            "label": "Snooze all",
            // The menu's first line: what the times apply to.
            "heading": format!(
                "Snooze {} for",
                if snoozable == 1 { "1 ping".to_string() } else { format!("all {snoozable}") }
            ),
            "choices": super::work_cards::snooze_choices(
                json!({ "type": "inboxPings", "op": "snooze" }),
            ),
        })
    };
    let unread = unread_keys(rows);
    let mark_all_read = if unread.is_empty() {
        Value::Null
    } else {
        json!({
            "label": "Mark all as read",
            "hint": super::inbox_hints::PINGS_READ,
            "command": { "type": "markAllInboxRead", "pingKeys": unread, "undo": true },
        })
    };
    json!({
        "label": crate::extras::work_panel::ASKS_GROUP_NAME,
        "count": with_duplicates(rows).count(),
        "folded": folded,
        "toggle": { "type": "inboxPings", "op": if folded { "unfold" } else { "fold" } },
        "snoozeAll": snooze_all,
        "markAllRead": mark_all_read,
        "dismissAll": super::inbox_dismiss_all::action(rows),
    })
}

/// `inboxPings {op}`: `fold` / `unfold` the header, `read` the pings named in `keys`, `snooze`
/// every ping that has a Snooze for the length picked, or `dismissAll` and its `undoDismissAll`.
pub fn handle(
    state: &mut ChatState,
    context: &ChatContext,
    params: &Map<String, Value>,
    next_request_id: &mut impl FnMut() -> u64,
) -> Vec<Effect> {
    match params.get("op").and_then(Value::as_str).unwrap_or_default() {
        "fold" => {
            state.extras.panels.inbox_pings.folded = true;
            state.core.request_publish();
            Vec::new()
        }
        "unfold" => {
            state.extras.panels.inbox_pings.folded = false;
            state.core.request_publish();
            Vec::new()
        }
        "read" => {
            let keys: Vec<String> = params
                .get("keys")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(str::to_string)
                .collect();
            mark_keys_read(state, keys, next_request_id()).0
        }
        "snooze" => {
            let length = SnoozeFor::from_params(params).unwrap_or(SnoozeFor::Hours(1));
            snooze_all(state, context, length, next_request_id)
        }
        "dismissAll" => super::inbox_dismiss_all::press(state, context, next_request_id()),
        "undoDismissAll" => {
            super::inbox_dismiss_all::undo(state, params.get("id").and_then(Value::as_u64));
            Vec::new()
        }
        _ => Vec::new(),
    }
}

/// Marks `keys` read here at once and tells gxserver, which keeps them for every client. Returns
/// the call and the keys that were not read before, which an Undo makes unread again.
pub(crate) fn mark_keys_read(
    state: &mut ChatState,
    keys: Vec<String>,
    request_id: u64,
) -> (Vec<Effect>, Vec<String>) {
    let known = read_keys(state);
    let mut fresh: Vec<String> = keys
        .into_iter()
        .filter(|key| !known.contains(key))
        .collect();
    fresh.dedup();
    if fresh.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let panel = &mut state.extras.panels.inbox_pings;
    for key in &fresh {
        panel.unread.remove(key);
        panel.key_owners.insert(key.clone(), request_id);
    }
    panel.read.extend(fresh.iter().cloned());
    (
        vec![send_pings(state, "pingsRead", &fresh, true, request_id)],
        fresh,
    )
}

/// The Undo of a Mark all as read on pings: `keys` are unread again here at once (gxserver's copy
/// is hidden until its frame drops them) and gxserver takes them off its list (`pingsUnread`; an
/// older gxserver refuses it quietly and the undo holds on this client while the app runs).
pub(crate) fn mark_keys_unread(
    state: &mut ChatState,
    keys: &[String],
    request_id: u64,
) -> Option<Effect> {
    if keys.is_empty() {
        return None;
    }
    let panel = &mut state.extras.panels.inbox_pings;
    for key in keys {
        panel.read.remove(key);
        panel.unread.insert(key.clone());
        panel.key_owners.insert(key.clone(), request_id);
    }
    Some(send_pings(state, "pingsUnread", keys, false, request_id))
}

fn send_pings(
    state: &mut ChatState,
    kind: &str,
    keys: &[String],
    mark_read: bool,
    request_id: u64,
) -> Effect {
    state
        .extras
        .panels
        .inbox_pings
        .read_requests
        .insert(request_id, (mark_read, keys.to_vec()));
    state.core.request_publish();
    Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(json!({
            "kind": kind,
            "keys": keys,
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
        })),
    }
}

/// Runs every ping's own Snooze for `length`: the same call a single Snooze sends (a work ask or
/// to-do's `snoozeWorkAsk`, a form or page's `snoozeQuestion`), so each moves to Snoozed on its
/// own and comes back with its own Unsnooze.
fn snooze_all(
    state: &mut ChatState,
    context: &ChatContext,
    length: SnoozeFor,
    next_request_id: &mut impl FnMut() -> u64,
) -> Vec<Effect> {
    // One refusal for the lot, not one per ping.
    if let Err(message) = length.ends_at(context.now_millis()) {
        return vec![super::actions::snooze_refused(message)];
    }
    let dock = super::work_cards::dock(state, context);
    let rows: Vec<Value> = dock["rows"].as_array().cloned().unwrap_or_default();
    let commands: Vec<Value> = with_duplicates(&rows)
        .filter_map(|row| {
            row["snooze"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|choice| choice["command"].is_object())
                .map(|choice| choice["command"].clone())
        })
        .collect();
    let mut effects = Vec::new();
    for command in commands {
        match text(&command, "type") {
            "snoozeWorkAsk" => {
                if let Some(effect) = super::actions::snooze_work_ask(
                    state,
                    context,
                    text(&command, "key"),
                    text(&command, "item"),
                    text(&command, "ask"),
                    length,
                    next_request_id(),
                ) {
                    effects.push(effect);
                }
            }
            "snoozeQuestion" => effects.extend(crate::questions::later::snooze_at(
                state,
                text(&command, "id"),
                length,
                context.now_millis(),
            )),
            _ => {}
        }
    }
    effects
}

/// Reconciles local `read` / `unread` overlays once gxserver's `read_ping_keys` agrees and no
/// ping-read RPC is in flight.
pub fn reconcile(state: &mut ChatState) {
    if !state.extras.panels.inbox_pings.read_requests.is_empty()
        || state.session.server_inbox_version.is_none()
    {
        return;
    }
    let wire: BTreeSet<&str> = state
        .session
        .read_ping_keys
        .iter()
        .map(String::as_str)
        .collect();
    let has_settled_read = state
        .extras
        .panels
        .inbox_pings
        .read
        .iter()
        .any(|key| wire.contains(key.as_str()));
    let has_settled_unread = state
        .extras
        .panels
        .inbox_pings
        .unread
        .iter()
        .any(|key| !wire.contains(key.as_str()));
    if !has_settled_read && !has_settled_unread {
        return;
    }
    let panel = &mut state.extras.panels.inbox_pings;
    panel.read.retain(|key| !wire.contains(key.as_str()));
    panel.unread.retain(|key| wire.contains(key.as_str()));
    panel
        .key_owners
        .retain(|key, _| panel.read.contains(key) || panel.unread.contains(key));
}

/// The answer to a `pingsRead` or `pingsUnread` call. Against an older gxserver that does not know
/// the kind, keeps the local mark quietly; on a real error (offline/timeout/5xx), rolls back only
/// keys still owned by this request (never a newer superseding op) and shows a short error toast.
/// `None` when `request_id` is not one of these.
pub fn settle(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
) -> Option<Vec<Effect>> {
    let (mark_read, keys) = state
        .extras
        .panels
        .inbox_pings
        .read_requests
        .remove(&request_id)?;
    let Err(message) = answer else {
        reconcile(state);
        return Some(Vec::new());
    };
    state.core.claim_refusal();
    let lower = message.to_ascii_lowercase();
    let unsupported_by_old_server = lower.contains("unknown")
        || lower.contains("unsupported")
        || lower.contains("invalid kind")
        || lower.contains("not supported");
    if unsupported_by_old_server {
        return Some(Vec::new());
    }
    let mut rolled_back_any = false;
    {
        let panel = &mut state.extras.panels.inbox_pings;
        for key in &keys {
            if panel.key_owners.get(key) != Some(&request_id) {
                continue;
            }
            panel.key_owners.remove(key);
            rolled_back_any = true;
            if mark_read {
                panel.read.remove(key);
            } else {
                panel.unread.remove(key);
            }
        }
    }
    reconcile(state);
    if !rolled_back_any {
        return Some(Vec::new());
    }
    state.core.request_publish();
    let prefix = if mark_read {
        "Not marked read"
    } else {
        "Not marked unread"
    };
    Some(vec![Effect::Toast {
        level: "error".to_string(),
        message: crate::session::error_card::failure_toast_message(prefix, &message),
    }])
}
