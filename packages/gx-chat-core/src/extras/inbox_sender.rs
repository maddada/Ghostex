//! Who sent an item of the Inbox, and what opens their chat where they sent it: one answer for every
//! row, open or under Recent, its card, the notice card and the Inbox of every project.
//!
//! CDXC:Coordinators 2026-12-28 DECISION:
//! User: "in the pings, i wish there was a way to jump to the original worker that send a ping/review/etc inbox item this would be very useful". So an item another chat sent has `sender` (its name and agent) and `openThread`: the row shows the sender under the pointer or the keyboard and a click on it opens that chat, its card says "From" and the name, and Open the chat stands in its menu. The chat opens where the item was sent, marked for a moment, without waking it (`read`), and offers the way back (`back`). An item of the chat on screen, or of Ghostex itself, has none. Supersedes the unnamed Jump to context button, which only a thread's own to-do had (2026-11-20, Q4255 and Q4263).
//! SEE-ALSO: server/src/server/coordinator_open_http.rs (`read`), coordinator_threads.rs
//! (`settle_open`), apps/desktop/src/app/native_chat/item_sender.rs, apps/desktop/src/app/gx_store/chat_follow.rs.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::state::ChatState;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The chat's threads by their session, with what is known of each: its name, its agent, whether it
/// was closed. The thread list knows most; a work item still names one that left the list.
pub(super) struct Threads<'a>(HashMap<&'a str, Vec<&'a Value>>);

impl<'a> Threads<'a> {
    pub(super) fn of(state: &'a ChatState) -> Self {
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
    pub(super) fn say(&self, thread: &Value, field: &str) -> String {
        let known = self.0.get(text(thread, "sessionId"));
        std::iter::once(thread)
            .chain(known.into_iter().flatten().copied())
            .map(|thread| text(thread, field).trim())
            .find(|words| !words.is_empty())
            .unwrap_or_default()
            .to_string()
    }

    pub(super) fn is_closed(&self, thread: &Value) -> bool {
        let closed =
            |thread: &Value| thread["closed"] == true || !text(thread, "resolvedAt").is_empty();
        closed(thread)
            || (self.0.get(text(thread, "sessionId")))
                .is_some_and(|known| known.iter().any(|thread| closed(thread)))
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
pub(super) struct Origin {
    /// `{projectId, sessionId, serverId?, title?}`, or `null` for this chat itself.
    pub(super) thread: Value,
    /// When it was sent, in epoch ms.
    pub(super) at: Option<i64>,
    /// What an agent finds it by: `Q56`, `S12`, `W34` or `/visual/<id>`.
    pub(super) reference: String,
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

pub(super) fn origin_of(state: &ChatState, threads: &Threads, row: &Value) -> Origin {
    let status = match text(&row["markUnread"], "statusId") {
        "" => text(row, "statusId"),
        status => status,
    };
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
    // What only the user may allow names the threads that wait for it.
    let waits = (row["kind"] == super::owner_asks::KIND)
        .then(|| threads.titled(text(row, "thread")).cloned())
        .flatten();
    // An ask of a work item, a thread's approval and a finished item bring their own.
    Origin {
        thread: waits.unwrap_or_else(|| row["asker"].clone()),
        at: row["askedAt"].as_i64(),
        reference: [text(row, "tag"), text(row, "item")]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default()
            .to_string(),
    }
}

/// Puts the sender on `row`, and what opens its chat when another chat sent it. Whether this chat
/// itself did.
pub(super) fn name_sender(
    state: &ChatState,
    threads: &Threads,
    origin: &Origin,
    row: &mut Value,
) -> bool {
    let thread = &origin.thread;
    let session = text(thread, "sessionId");
    let own = session == state.identity.session_id || thread.is_null();
    row["sentAt"] = json!(origin.at);
    if own {
        row["sender"] = json!({ "own": true, "title": "This chat" });
        return true;
    }
    let title = threads.say(thread, "title");
    row["sender"] = json!({
        "own": false,
        "title": if title.is_empty() { "Another chat" } else { title.as_str() },
        "agent": threads.say(thread, "agent"),
    });
    if !session.is_empty() && threads.say(thread, "noReply") != "gone" {
        row["openThread"] = json!({
            "type": "openCoordinatorThread",
            "serverId": threads.say(thread, "serverId"),
            "projectId": text(thread, "projectId"),
            "sessionId": session,
            // What the chat it opens is for: `visit_of`.
            "at": origin.at,
            "read": true,
            "back": { "key": row["key"], "title": row["title"] },
        });
    }
    false
}

/// Names the sender of every open row.
pub(super) fn add(state: &ChatState, rows: &mut [Value]) {
    if rows.is_empty() {
        return;
    }
    let threads = Threads::of(state);
    for row in rows {
        let origin = origin_of(state, &threads, row);
        name_sender(state, &threads, &origin, row);
    }
}

/// What a press that opens a chat to be read says about it, for the host once gxserver answered:
/// when the item was sent (`at`), the item to come back to (`back`), that nothing is woken (`read`)
/// and, in Ghostex Flow, that it opens beside what is there (`beside`).
pub(super) fn visit_of(action: &crate::action::UserAction) -> Value {
    let said = ["at", "back", "read", "beside"]
        .into_iter()
        .filter_map(|name| Some((name.to_string(), action.param(name)?.clone())))
        .filter(|(_, value)| !value.is_null());
    Value::Object(said.collect())
}
