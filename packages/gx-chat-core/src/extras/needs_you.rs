//! A session's Needs you to-dos (`ghostex needs-you add`, server/src/session_needs_you/) as rows of
//! the dock above its chat box: the title, Done (or the agent's one-click answers) and Reply, and
//! the command to run as a chip that copies it.
//!
//! They are a coordinator ask's Done row in every way the renderers see (`kind: "ask"`), and their
//! buttons send the ask's own `coordinatorBoardAnswer`, naming the to-do's tag as `item`: gxserver
//! records the answer once (`session_needs_you::route_board_answer`) and the chat then sends
//! "Q61: Done" to the agent, queued after a working turn like any message. So Done, Reply,
//! Dismiss, the one-click lock and the retry after a restart are the ask's, not a copy of them.
//!
//! CDXC:SessionChat 2026-11-16 DECISION:
//! User (Q59 "B. A to-do any session can add", Q64 "phone OTA"): the to-do shows as a row in that
//! session's dock above the chat box with Done and Reply, and a command as a chip the user clicks
//! to copy; the phone gets the same row in the same change (copy also in the row's long-press
//! menu), over the air.
//! SEE-ALSO: packages/gx-chat-core/src/extras/work_cards/dock.rs (`dock_with` adds these rows),
//! apps/desktop/src/app/native_chat/work_cards/ (`dock_row`'s command chip),
//! apps/mobile/app/src/chat/native/cards/WorkCards.tsx (`DockRow`'s command chip).

use serde_json::{json, Value};

use super::work_cards::{at_ms, Turn};
use crate::state::{ChatContext, ChatState};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether the session has an open or recently settled to-do, so the dock reads the chat's turns for it.
pub fn has_items(state: &ChatState) -> bool {
    let Some(value) = state.session.needs_you.as_ref() else {
        return false;
    };
    value["items"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
        || value["settled"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        || value["statuses"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
}

/// The description an opened row shows: the agent's detail (the command itself is rendered in its
/// own command strip under the detail with Copy and Run it).
fn body(item: &Value) -> String {
    let detail = text(item, "detail").trim();
    crate::transcript::native_markdown::ask_markdown(detail)
}

/// The live and snoozed rows, each with when it was asked (or when its snooze ends).
/// Supports the same 1h / 6h / 24h Snooze menu and Snoozed (N) shelf as work asks (Q4686 A).
pub fn rows_split(
    state: &ChatState,
    context: &ChatContext,
    turns: &[Turn],
    now_ms: i64,
    show_in_chat: impl Fn(&[Turn], i64, &str) -> Value,
    reply_name: impl Fn(&str) -> String,
) -> (Vec<(i64, Value)>, Vec<(i64, Value)>) {
    let _ = context;
    let Some(items) = state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["items"].as_array())
    else {
        return (Vec::new(), Vec::new());
    };
    let mut live = Vec::new();
    let mut snoozed_rows = Vec::new();
    for item in items {
        let tag = text(item, "tag");
        if tag.is_empty() {
            continue;
        }
        let title = text(item, "title");
        let key = format!("needs-you:{tag}");
        // CDXC:SessionChat 2026-12-07 DECISION:
        // User, of a ping still in the Inbox after they picked its answer on a slow gxserver: "i
        // already answered this but still showing in pings area ... please fix!". A to-do this
        // client answered (a pick, Done, a Reply, Dismiss) leaves the dock at once, before
        // gxserver confirms; other clients drop it with the server's frame. A refused answer
        // takes its pick back (`coordinator_board::settle_answer`), so the row returns with a
        // toast saying why.
        if state
            .extras
            .panels
            .board_answer_for(&key, text(item, "askedAt"))
            .is_some()
        {
            continue;
        }
        let at = at_ms(text(item, "askedAt")).unwrap_or(now_ms);
        // `needs-you add --recommended`: its answer is starred as an `item ask`'s is.
        let recommended = text(item, "recommended");
        let button = |label: &str| {
            let mut button = json!({
                "label": label,
                "recommended": !recommended.is_empty() && label.eq_ignore_ascii_case(recommended),
                "command": {
                    "type": "coordinatorBoardAnswer",
                    "key": key,
                    "item": tag,
                    "label": label,
                    "text": format!("{tag}: {label}"),
                },
            });
            // `needs-you add --answer-detail`: the answer's short description, behind an "i" on
            // its button (CDXC:Coordinators 2026-12-12 in server/src/session_needs_you/answer_details.rs).
            if let Some(description) = item["answerDetails"][label]
                .as_str()
                .filter(|description| !description.trim().is_empty())
            {
                button["description"] = json!(description);
            }
            // An answer that goes on in this chat: the all-projects Inbox opens the chat on it.
            if item["opensChat"]
                .as_array()
                .is_some_and(|labels| labels.iter().any(|known| known.as_str() == Some(label)))
            {
                button["opensChat"] = json!(true);
            }
            button
        };
        let offered: Vec<&str> = item["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let buttons: Vec<Value> = if offered.is_empty() {
            // A question answered in words has only Reply (`asks_a_question`).
            if super::work_cards::asks_a_question(title) {
                Vec::new()
            } else {
                vec![button("Done")]
            }
        } else {
            offered.iter().map(|label| button(label)).collect()
        };
        let is_snoozed = super::work_cards::snoozed(item, &key, state, now_ms);
        let snooze = super::work_cards::snooze_choices(
            json!({ "type": "snoozeWorkAsk", "key": key, "item": tag, "ask": "" }),
        );
        let command = text(item, "command");
        let runnable = super::needs_you_command::can_run_command(command);
        let mut row = json!({
            "key": key,
            "kind": "ask",
            "needsYou": true,
            "tag": tag,
            "status": "needs",
            "title": title,
            "titleRuns": crate::questions::form_links::word_runs(title),
            "body": body(item),
            // A to-do with a detail shows Details on its row, its answers in the panel
            // (`work_cards::details_fields`); its command strip stays on the row and in the panel.
            "details": super::work_cards::details_fields(text(item, "detail")).0,
            "preview": super::work_cards::details_fields(text(item, "detail")).1,
            "hasDetail": super::work_cards::has_detail(text(item, "detail")),
            "command": command,
            "runCommand": if runnable {
                super::needs_you_command::run_action(&key, tag, "")
            } else {
                Value::Null
            },
            "runLabel": super::needs_you_command::run_label(command),
            "stopCommand": if runnable {
                super::needs_you_command::stop_action(&key, tag, "")
            } else {
                Value::Null
            },
            "commandRun": super::needs_you_command::current_run(state, &key),
            "age": crate::transcript::message_time::age_label(now_ms, at),
            "detail": [],
            "buttons": buttons,
            "reply": { "item": tag, "key": key, "tag": "", "name": reply_name(title), "title": super::work_cards::reply_title(title) },
            // Its question by its words (`transcript/item_references.rs`).
            "mention": super::work_cards::question_links(state, title, &[tag.to_string()]).0,
            "reference": super::work_cards::question_links(state, title, &[tag.to_string()]).1,
            // Dismiss, as every other ask's (CDXC:Coordinators 2026-12-24 in
            // `inbox_menu`). It sends the agent nothing now; gxserver tells it with its next message
            // (server/src/session_chat_dismissed.rs, where the quiet-dismiss decision lives). It
            // goes through Clear Inbox's own action, with no toast: it waits in Recent, where Mark
            // as unread brings it back (extras/actions.rs, CDXC:Coordinators 2026-12-08).
            "dismiss": { "type": "markAllInboxRead", "pageIds": [], "todoTags": [tag] },
            "dismissLabel": "Discard",
            "snooze": snooze,
            "chips": [],
            "needs": true,
            "holds": item["holds"] == true,
        });
        super::connect_card::place(
            state,
            &super::connect_card::ConnectRow {
                key: &key,
                item: tag,
                ask: "",
                title,
                detail: text(item, "detail"),
                command,
            },
            &mut row,
        );
        row["showInChat"] = show_in_chat(turns, at, &key);
        // A question whether to merge comes from the thread that sent its status (gxserver
        // `merge_asks.rs`), as `inbox_sender` names it.
        if let Some((project, session)) = text(item, "threadRef").split_once(':') {
            row["asker"] = json!({
                "projectId": project,
                "sessionId": session,
                "title": text(item, "thread"),
            });
        }
        // If a to-do (e.g. from an older server) links a Live page that is not already open in
        // Pings, expose the floating card's native "Open Live page" button in its footer
        // (CDXC:Coordinators 2026-12-15 DECISION on G6vgz.Q1609).
        if let Some(url) = super::work_cards::first_live_page_url(text(item, "detail"))
            .or_else(|| super::work_cards::first_live_page_url(title))
        {
            row["statusAction"] = super::inbox_statuses::status_action("Open Live page", &url);
        }
        // Only a reminder (re-filed by Ghostex, or back from a snooze): a clock
        // (`work_cards::reminder_of`).
        if super::work_cards::reminder_of(item, &key, state, now_ms) {
            row["reminder"] = json!(true);
        }
        if is_snoozed {
            let back = super::work_cards::snooze_end(item, &key, state);
            row["snooze"] = Value::Null;
            row["age"] = json!(super::work_cards::back_in(back, now_ms));
            row["unsnooze"] = json!({
                "type": "unsnoozeWorkAsk",
                "key": key,
                "item": tag,
                "ask": "",
            });
            snoozed_rows.push((back, row));
        } else {
            live.push((at, row));
        }
    }
    (live, snoozed_rows)
}

/// Recent's Mark as unread on a to-do (answered, done or dismissed): it is open again, back where
/// it was, and gxserver keeps it so on every client (`/api/coordinatorBoard {op: "restore"}`,
/// server/src/session_needs_you/store.rs `restore`). A Dismiss the agent was not told of yet is
/// never told.
///
/// With `later` it comes back only then (Recent's Ask again later).
pub fn reopen(
    state: &mut ChatState,
    tag: &str,
    later: Option<ghostex_gx_protocol::snooze::SnoozeFor>,
    now_ms: i64,
    request_id: u64,
) -> crate::effect::Effect {
    let key = format!("needs-you:{tag}");
    let previous_answer = state.extras.panels.board_answers.remove(&key);
    let previous_version = state.extras.panels.board_answer_versions.remove(&key);
    state.extras.panels.board_change_requests.insert(
        request_id,
        crate::state::PendingBoardChange::ReopenTodo {
            key,
            previous_answer,
            previous_version,
        },
    );
    state.core.request_publish();
    let mut params = serde_json::Map::from_iter([
        ("projectId".to_string(), json!(state.identity.project_id)),
        ("sessionId".to_string(), json!(state.identity.session_id)),
        ("op".to_string(), json!("restore")),
        ("item".to_string(), json!(tag)),
    ]);
    if let Some(later) = later {
        let mut length = serde_json::Map::new();
        later.write(&mut length, now_ms);
        params.insert("later".to_string(), Value::Object(length));
    }
    crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(Value::Object(params)),
    }
}

/// The card of the to-do `tag`, however long ago it was settled, for the chip of a message that
/// answered it (`reply_cards.rs`): its read-only view, or just the key of its open card.
pub(super) fn reply_card(state: &ChatState, now_ms: i64, tag: &str) -> Option<Value> {
    let settled = answered_rows(state, &[], now_ms, i64::MAX, |_, _, _| Value::Null)
        .into_iter()
        .map(|(_, row)| row)
        .find(|row| text(row, "tag").eq_ignore_ascii_case(tag));
    settled.or_else(|| {
        let items = state.session.needs_you.as_ref()?["items"].as_array()?;
        let item = items
            .iter()
            .find(|item| text(item, "tag").eq_ignore_ascii_case(tag))?;
        Some(json!({
            "key": format!("needs-you:{}", text(item, "tag")),
            "title": text(item, "title"),
        }))
    })
}

/// Recently answered, done and not needed to-dos for the Inbox's Recent drawer (Q4684 A).
pub fn answered_rows(
    state: &ChatState,
    turns: &[Turn],
    now_ms: i64,
    kept_ms: i64,
    show_in_chat: impl Fn(&[Turn], i64, &str) -> Value,
) -> Vec<(i64, Value)> {
    let Some(items) = state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["settled"].as_array())
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| matches!(text(item, "outcome"), "answered" | "done" | "dismissed"))
        .filter_map(|item| {
            let at = at_ms(text(item, "at"))?;
            if now_ms - at > kept_ms {
                return None;
            }
            let tag = text(item, "tag");
            let key = format!("answered:needs-you:{tag}");
            let dismissed = text(item, "outcome") == "dismissed";
            let outcome = if dismissed {
                "Discarded".to_string()
            } else {
                super::recent_answers::outcome(text(item, "answer"))
            };
            let mut row = json!({
                "key": key,
                "kind": "answered",
                // A to-do's open row is a checkbox (`row_mark`), with or without answers.
                "askKind": "todo",
                // Back under Pings (or Blocked, for one that holds its thread), unread
                // (`reopen`). Not one whose agent was told to merge (gxserver `merge_asks.rs`).
                "markUnread": if item["staysDone"] == true {
                    Value::Null
                } else {
                    json!({ "type": "markInboxUnread", "todoTag": tag })
                },
                // Its read-only view says "Discarded 5m ago" where an answer's says "Answered".
                "settledWord": if dismissed { "Discarded" } else { "" },
                "title": text(item, "title"),
                "titleRuns": crate::questions::form_links::word_runs(text(item, "title")),
                "outcome": outcome,
                "age": crate::transcript::message_time::age_label(now_ms, at),
                "at": at,
                "tag": tag,
                // Its read-only view (`recent_answers`): a to-do settled before 2026-12-04 kept
                // its details and answers too (server/src/session_needs_you/store.rs).
                "body": crate::transcript::native_markdown::ask_markdown(text(item, "detail")),
                "readOnly": super::recent_answers::read_only(
                    &super::recent_answers::labels_of(&item["answers"]),
                    text(item, "answer"),
                    text(item, "answerNote"),
                ),
            });
            if !text(item, "command").is_empty() {
                row["readOnly"]["command"] = json!(text(item, "command"));
            }
            row["showInChat"] = show_in_chat(turns, at, &key);
            Some((at, row))
        })
        .collect()
}
