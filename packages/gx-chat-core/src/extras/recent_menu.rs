//! What a row under the Inbox's Recent still says and takes: who sent it, a Reply to them, another
//! answer, and the ways back to it. `inbox_menu.rs` puts them in order.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User, of a question answered a moment ago: "i answered this card in my inbox but now i can't see which worker sent this or reply about it or anything please give me 3 dots on those "Recent" ones with a menu of actions". So the card a row under Recent opens names its sender (`sender`), and the row has a menu: Reply first, then another answer, then what puts it back in the Inbox, then the chat it came from and Copy. What can't work for a row is left out. A Reply goes to the thread that sent it and opens it again when it was closed, or to this chat when that thread is gone, had its worktree cleaned up or runs on another computer. Asked whether the name also stands on the row, the user picked "Yes, but the name only on the card" (Q3300).
//! User, later that day, of the thread's name on a second line under Reply: "let's not have the name of the actual worker agent show up under the word reply. It should be like reply to. It should be one word, one line for all of this." So every row of the menu is one line: "Reply to" and the name of who reads it (`replyLabel`), cut at its end when it is long.
//! SEE-ALSO: server/src/session_needs_you/recent_reply.rs sends the words.

use std::collections::HashMap;

use ghostex_gx_protocol::card_words;
use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState, PendingBoardChange};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The chat's threads by their session, with what is known of each: its name, its agent, whether it
/// can still be written to. The thread list knows most; a work item still names one that left it.
struct Threads<'a>(HashMap<&'a str, Vec<&'a Value>>);

impl<'a> Threads<'a> {
    fn of(state: &'a ChatState) -> Self {
        let listed = (state.session.coordinator_threads.as_deref())
            .and_then(|threads| threads["threads"].as_array())
            .into_iter()
            .flatten();
        let on_items = super::work_source::work_of(state)
            .and_then(|work| work["items"].as_array())
            .into_iter()
            .flatten()
            .flat_map(|item| item["threads"].as_array().into_iter().flatten());
        let mut known: HashMap<&str, Vec<&Value>> = HashMap::new();
        for thread in listed.chain(on_items) {
            known
                .entry(text(thread, "sessionId"))
                .or_default()
                .push(thread);
        }
        known.remove("");
        Self(known)
    }

    /// The first words any of them has for `field` of `thread`, its own first.
    fn say(&self, thread: &Value, field: &str) -> String {
        let known = self.0.get(text(thread, "sessionId"));
        std::iter::once(thread)
            .chain(known.into_iter().flatten().copied())
            .map(|thread| text(thread, field).trim())
            .find(|words| !words.is_empty())
            .unwrap_or_default()
            .to_string()
    }

    /// The one thread called `title`: a status from before 2026-12-28 names its thread by title.
    fn titled(&self, title: &str) -> Option<&'a Value> {
        let title = title.trim();
        let mut found = (self.0.values().filter_map(|known| known.first()))
            .filter(|thread| !title.is_empty() && text(thread, "title").trim() == title);
        found.next().copied().filter(|_| found.next().is_none())
    }
}

/// Where a row came from.
#[derive(Default)]
struct Origin {
    /// `{projectId, sessionId, serverId?, title?}`, or `null` for this chat itself.
    thread: Value,
    /// When it was sent, in epoch ms.
    at: Option<i64>,
    /// What an agent finds it by: `Q56`, `S12`, `W34` or `/visual/<id>`.
    reference: String,
}

fn page_id(row: &Value) -> &str {
    [
        text(&row["open"]["page"], "pageId"),
        text(row, "pageId"),
        text(&row["markUnread"], "pageId"),
        text(&row["open"], "id"),
    ]
    .into_iter()
    .find(|id| !id.is_empty())
    .unwrap_or_default()
}

fn origin_of(state: &ChatState, threads: &Threads, row: &Value) -> Origin {
    let status = text(&row["markUnread"], "statusId");
    if !status.is_empty() {
        let notes = super::inbox_statuses::notes(state);
        let Some(note) = notes.iter().find(|note| text(note, "id") == status) else {
            return Origin::default();
        };
        let thread = match text(note, "threadRef").split_once(':') {
            Some((project, session)) => json!({
                "projectId": project,
                "sessionId": session,
                "title": text(note, "thread"),
            }),
            None => (threads.titled(text(note, "thread")).cloned())
                // Its name is all there is of it: shown, but nothing opens it.
                .or_else(|| {
                    let title = text(note, "thread").trim();
                    (!title.is_empty()).then(|| json!({ "title": title }))
                })
                .unwrap_or(Value::Null),
        };
        return Origin {
            thread,
            at: super::work_cards::at_ms(text(note, "sentAt")),
            reference: status.to_string(),
        };
    }
    let page = page_id(row);
    if !page.is_empty() {
        let view = state.session.resource_index.view();
        let entry = view.page_by_id_ignore_ascii_case(page);
        let thread = entry
            .and_then(|entry| entry.from_thread.as_ref().or(entry.thread.as_ref()))
            .map(|thread| {
                json!({
                    "projectId": thread.project_id,
                    "sessionId": thread.session_id,
                    "title": thread.title,
                })
            });
        let is_page = row["askKind"] == "page" || row["kind"] == "withdrawnPage";
        return Origin {
            thread: thread.unwrap_or(Value::Null),
            at: entry.and_then(|entry| entry.at_ms),
            reference: if is_page {
                format!("/visual/{page}")
            } else {
                String::new()
            },
        };
    }
    // An ask of a work item, a thread's approval and a finished item bring their own.
    Origin {
        thread: row["asker"].clone(),
        at: row["askedAt"].as_i64(),
        reference: [text(row, "tag"), text(row, "item")]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default()
            .to_string(),
    }
}

/// Puts on each Recent row who sent it and what it still takes.
pub(super) fn add(state: &ChatState, rows: &mut [Value]) {
    if rows.is_empty() {
        return;
    }
    let threads = Threads::of(state);
    let replies = (state.session.needs_you.as_ref())
        .is_some_and(|needs_you| needs_you["repliesFromRecent"] == true);
    for row in rows {
        fill(state, &threads, replies, row);
    }
}

fn fill(state: &ChatState, threads: &Threads, replies: bool, row: &mut Value) {
    let origin = origin_of(state, threads, row);
    let thread = &origin.thread;
    let session = text(thread, "sessionId");
    let own = session == state.identity.session_id || thread.is_null();
    let title = threads.say(thread, "title");
    let away = threads.say(thread, "serverId");
    // Only a coordinator's own thread is written to; any other is opened and named.
    // One that was deleted, or whose worktree was cleaned up, can't read anything any more.
    let no_reply = threads.say(thread, "noReply");
    let takes_words = !own && !session.is_empty() && away.is_empty() && no_reply.is_empty();
    row["sender"] = if own {
        json!({ "own": true, "title": "This chat" })
    } else {
        json!({
            "own": false,
            "title": if title.is_empty() { "Another chat" } else { title.as_str() },
            "agent": threads.say(thread, "agent"),
        })
    };
    if !own && !session.is_empty() && no_reply != "gone" {
        row["openThread"] = json!({
            "type": "openCoordinatorThread",
            "serverId": away,
            "projectId": text(thread, "projectId"),
            "sessionId": session,
            "at": origin.at,
        });
    }
    // Asked further up than what is loaded: the jump loads its way there.
    if own && !row["showInChat"].is_object() {
        if let Some(at) = origin.at {
            row["showInChat"] =
                json!({ "type": "sentHistoryJump", "messageId": "", "timestamp": at });
        }
    }
    let key = text(row, "key").to_string();
    let words = super::work_cards::reply_title(text(row, "title"));
    let answer = match text(&row["readOnly"], "answer") {
        "" => text(row, "outcome"),
        answer => answer,
    }
    .to_string();
    if replies {
        row["origin"] = json!({
            "about": { "title": words, "reference": origin.reference, "answer": answer },
            "thread": if takes_words {
                json!({
                    "projectId": text(thread, "projectId"),
                    "sessionId": session,
                    "title": title,
                })
            } else {
                // The one that reads it here is told whose it was.
                json!({ "title": if own { "" } else { title.as_str() } })
            },
        });
        let mut reply = json!({
            "key": key,
            "name": super::work_cards::reply_name(text(row, "title")),
            "title": words,
            "send": { "type": "recentReply", "op": "reply", "key": key },
        });
        reply[super::inbox_undo::PARAM] = json!(key);
        row["replyTo"] = reply;
        row["replyLabel"] = json!(if own || (takes_words && title.is_empty()) {
            "Reply".to_string()
        } else if takes_words {
            format!("Reply to {title}")
        } else {
            "Reply to this chat".to_string()
        });
        let others: Vec<Value> = (row["changes"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .filter(|choice| *choice != answer)
            .map(|choice| {
                let mut command = json!({
                    "type": "recentReply",
                    "op": "change",
                    "key": key,
                    "text": choice,
                    "undoLabel": choice,
                });
                command[super::inbox_undo::PARAM] = json!(key);
                json!({ "label": choice, "command": command })
            })
            .collect();
        if !others.is_empty() && !answer.is_empty() {
            row["changeAnswer"] = json!(others);
        }
        if let Some(back) = later_of(state, row) {
            row["askLater"] = super::work_cards::snooze_choices(back);
        }
    }
    if row["readOnly"].is_object() {
        let body = text(row, "body").trim();
        let said = if answer.is_empty() {
            String::new()
        } else {
            format!("\n\nMy answer: {answer}")
        };
        let gap = if body.is_empty() { "" } else { "\n\n" };
        row["copyText"] = json!(format!("{}{gap}{body}{said}", text(row, "title").trim()));
    }
    if text(row, "reference").is_empty() {
        row["reference"] = json!(reference_link(state, row, &origin.reference));
    }
}

/// The command that opens a row again and puts it off, without its length: `markUnread` with the id
/// its open row is snoozed under. `None` for one that has reached its agent.
fn later_of(state: &ChatState, row: &Value) -> Option<Value> {
    // A to-do can be marked unread after Done too, so it can also come back later.
    let todo = row["markUnread"]["todoTag"].is_string();
    let mut back = if todo {
        row["markUnread"].clone()
    } else {
        super::inbox_catch_up::reopens(row)?
    };
    if text(&back, "type") != "markInboxUnread" {
        return None;
    }
    let page = text(&back, "pageId").to_string();
    let status = text(&back, "statusId").to_string();
    if !page.is_empty() {
        back["snoozeId"] = json!(page);
    } else if !status.is_empty() {
        let notes = super::inbox_statuses::notes(state);
        let note = notes.iter().find(|note| text(note, "id") == status)?;
        back["snoozeId"] = json!(super::inbox_statuses::snooze_id(note));
    }
    Some(back)
}

/// The link Copy reference copies, as the open row's.
fn reference_link(state: &ChatState, row: &Value, reference: &str) -> String {
    let title = text(row, "title");
    match reference.chars().next() {
        Some('Q' | 'T') => {
            super::work_cards::question_links(state, title, &[reference.to_string()]).1
        }
        Some('W') => {
            crate::transcript::item_references::work_item_link(title, reference).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// `recentReply {op, key, text}`: Reply on the Recent row `key`, or with `op: "change"` another of
/// its question's answers.
pub(super) fn send(
    state: &mut ChatState,
    context: &ChatContext,
    action: &UserAction,
    request_id: u64,
) -> Vec<Effect> {
    let param = |name: &str| {
        (action.param(name).and_then(Value::as_str))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let (key, op, words) = (param("key"), param("op"), param("text"));
    if words.is_empty() {
        return Vec::new();
    }
    let dock = super::work_cards::dock(state, context);
    let row = (dock["recent"].as_array().into_iter().flatten())
        .find(|row| text(row, "key") == key && row["origin"].is_object());
    let change = op == "change";
    let Some(row) = row else {
        return refused(&key, &words, change, "It is no longer in Recent.");
    };
    let origin = &row["origin"];
    let to_thread = !text(&origin["thread"], "sessionId").is_empty();
    // A thread's message stands in the thread's own chat.
    let bubble = if to_thread {
        None
    } else {
        let about = &origin["about"];
        let (title, answer) = (text(about, "title"), text(about, "answer"));
        let from = text(&origin["thread"], "title");
        let message = if change {
            card_words::recent_change(title, text(row, "tag"), from, answer, &words)
        } else {
            card_words::recent(title, text(about, "reference"), from, answer, &words)
        };
        crate::session::sends::begin_card_reply(state, context, &message)
    };
    let mut params = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        "item": "recent",
        "op": op,
        "text": words,
        "about": origin["about"],
        "thread": origin["thread"],
        "sendRequestId": format!("recent-{:032x}-{request_id}", context.random_ids[0]),
    });
    if change {
        params["ask"] = json!({ "item": text(row, "item"), "tag": text(row, "tag") });
    }
    state.extras.panels.board_change_requests.insert(
        request_id,
        PendingBoardChange::RecentReply {
            key,
            words,
            change,
            bubble,
            thread: text(&params["thread"], "sessionId")
                .is_empty()
                .then(String::new)
                .unwrap_or_else(|| text(&params["thread"], "title").to_string()),
        },
    );
    // Kept so that a call gxserver never answered goes again as it was.
    let calls = &mut state.extras.panels.board_answer_calls;
    calls.insert(request_id, params.clone());
    vec![Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(params),
    }]
}

/// gxserver took it: its bubble is the message now, in gxserver's own words. The reader hears of it
/// only that it went somewhere else than the menu said.
pub(super) fn sent(
    state: &mut ChatState,
    context: &ChatContext,
    answer: &Value,
    thread: &str,
    bubble: Option<String>,
) -> Vec<Effect> {
    let message = text(answer, "message");
    let here = answer["toThread"] != true;
    let bubble = match bubble {
        None if here
            && !message.is_empty()
            && !crate::session::sends::chat_shows(state, message) =>
        {
            crate::session::sends::begin_card_reply(state, context, message)
        }
        bubble => bubble,
    };
    if let Some(bubble) = bubble {
        crate::session::sends::settle_card_reply(state, &bubble, Ok(answer));
    }
    if thread.is_empty() || answer["toThread"] == true {
        return Vec::new();
    }
    vec![Effect::Toast {
        level: "info".to_string(),
        message: format!("{thread} is gone, so your message went to this chat."),
    }]
}

/// One gxserver refused: its bubble leaves the chat.
pub(super) fn not_sent(
    state: &mut ChatState,
    bubble: Option<&str>,
    (key, words, change): (&str, &str, bool),
    why: &str,
) -> Vec<Effect> {
    if let Some(bubble) = bubble {
        crate::session::sends::settle_card_reply(state, bubble, Err(()));
    }
    refused(key, words, change, why)
}

/// One that did not go: a Reply's box opens again with its words.
fn refused(key: &str, words: &str, change: bool, why: &str) -> Vec<Effect> {
    let what = if change {
        "Answer not changed"
    } else {
        "Reply not sent"
    };
    let message = crate::session::error_card::failure_toast_message(what, why);
    let mut effects = vec![Effect::Toast {
        level: "error".to_string(),
        message: message.clone(),
    }];
    if !change {
        effects.push(super::coordinator_board::reply_failed(key, words, &message));
    }
    effects
}
