//! "Statuses" in the Inbox: the Live pages that ask nothing (`Asker::seen_only`, a page published
//! with no `<gx-questions>`), which only report what was done or answer something the user asked.
//! The dock lists them in their own section under the asks (`work_cards::dock_with`), newest
//! first, each with the thread that sent it and when it was sent. Opening one counts as reading
//! it: its row moves to Recent, and so does one read through Read, Catch up or Mark all read
//! ([`read_rows`]), so a status can be found again for a day. They never count among the pings, sound or notify: the dock's
//! header shows them as a small gray number of their own (`statusCount`).
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User: "can we please make these live pages that are just reports about what was done or stuff
//! like that to answer questions i ask show as gray icon in the inbox and show in separate section
//! called "Statuses" and we need to show when the status was sent". A page with no question is a
//! status and a page with a question is an ask; Ghostex sorts them, agents label nothing. On the
//! mockups they picked B everywhere: its own section with the three newest statuses, the thread
//! name and the time, then "N more" and Mark all read (Q645, Q646), folding like Being built does
//! ("not always open. should be able to collapse statuses section like i can collapse being built
//! section"); a status opens like any page and opening it counts as reading it, so it moves to
//! Recent (Q647); a small gray number beside the pink pings, no sound, no notification, the pink
//! count staying asks only (Q648). Supersedes the 2026-11-19 rule that an opened page keeps its row
//! (questions/later.rs `seen_on_open`) and Q4683 A's "N pages from last turn" bundle.
//! SEE-ALSO: apps/desktop/src/app/native_chat/inbox_statuses.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx (the phone),
//! server/src/session_chat_open_questions.rs (statuses leave the pink dot and never notify).

use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState};

/// How many statuses the section shows before its "N more".
pub const SHOWN: usize = 3;

/// What this chat did to the Statuses section: folded to its header, or showing every status
/// instead of the first [`SHOWN`]. Kept per chat for as long as the app runs, as Being built's
/// open list is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusesState {
    pub folded: bool,
    pub all: bool,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether a dock row is a status: a Live page that asks nothing.
pub fn is_status(row: &Value) -> bool {
    row["page"] == true && row["seenOnly"] == true && !text(row, "pageId").is_empty()
}

/// The thread that posted page `id` in a coordinator's chat (the resource index's `thread`), or
/// "" for the coordinator's own pages and a plain session's.
fn thread_title(state: &ChatState, id: &str) -> String {
    state
        .session
        .resource_index
        .view()
        .records()
        .iter()
        .find(|entry| entry.kind == "page" && entry.id.eq_ignore_ascii_case(id))
        .and_then(|entry| entry.thread.as_ref())
        .map(|thread| thread.title.trim().to_string())
        .unwrap_or_default()
}

/// When a status was sent, as its row says it: the clock time today ("2:14 PM"), "Yesterday",
/// the weekday within a week ("Mon"), else the date ("04/12").
pub fn sent_label(at: i64, context: &ChatContext) -> String {
    use crate::transcript::message_time::{civil, clock_label};
    let sent = civil(at, context.utc_offset_minutes);
    let today = civil(context.now_millis(), context.utc_offset_minutes);
    match today.local_day - sent.local_day {
        days if days <= 0 => clock_label(at, context),
        1 => "Yesterday".to_string(),
        days if days < 7 => {
            // 1970-01-01 was a Thursday.
            const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
            DAYS[sent.local_day.rem_euclid(7) as usize].to_string()
        }
        _ => format!("{:02}/{:02}", sent.day, sent.month),
    }
}

/// A status's row: the dock's own row for the page (its Open, Seen, Snooze and Show in chat stay),
/// with the thread that sent it and when.
fn status_row(state: &ChatState, context: &ChatContext, at: i64, mut row: Value) -> Value {
    let id = text(&row, "pageId").to_string();
    row["kind"] = json!("status");
    row["status"] = json!("status");
    row["thread"] = json!(thread_title(state, &id));
    row["sent"] = json!(sent_label(at, context));
    row["sentTitle"] =
        crate::transcript::message_time::message_time(Some(at), context)["title"].clone();
    row["at"] = json!(at);
    row["unread"] = json!(true);
    // A status asks for nothing: it never counts among the pings.
    row["needs"] = json!(false);
    row
}

/// An opened status as a Recent row, as an answered page's row reads (`work_cards::dock_with`).
fn recent_row(at: i64, row: &Value, now_ms: i64) -> Value {
    json!({
        "key": format!("answered:status:{}", text(row, "pageId")),
        "kind": "answered",
        "askKind": "page",
        "title": row["title"],
        "outcome": "",
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
        "open": row["open"],
        "showInChat": row["showInChat"],
    })
}

/// The statuses marked read (Read, Catch up, Mark all read, or the page's own Mark as read) within
/// Recent's day, as Recent rows: the session's resource index keeps every page with its title, the
/// time it was sent and whether it was seen, after its row leaves the Inbox. `shown` holds the
/// Recent keys already listed (an opened status still waiting), which are skipped.
///
/// CDXC:Coordinators 2026-12-06 DECISION:
/// The user (through the coordinator, after the first build): statuses read through Read, Catch up
/// or Mark all read also go to Recent, "so they can be found again", as opened ones do.
pub fn read_rows(
    state: &ChatState,
    context: &ChatContext,
    shown: &[(i64, Value)],
) -> Vec<(i64, Value)> {
    let now_ms = context.now_millis();
    let removed: std::collections::BTreeSet<String> = crate::questions::later::removed_ids(state)
        .into_iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let mut out: Vec<(i64, Value)> = Vec::new();
    for entry in state.session.resource_index.view().records().iter() {
        let seen_only = entry.kind == "page" && (entry.awaits_seen || entry.tags.is_empty());
        let read = removed.contains(&entry.id.to_ascii_lowercase()) || entry.status == "answered";
        let Some(at) = entry.at_ms else {
            continue;
        };
        if !seen_only || !read || now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let key = format!("answered:status:{}", entry.id);
        if shown
            .iter()
            .chain(out.iter())
            .any(|(_, row)| text(row, "key") == key)
        {
            continue;
        }
        let open = match crate::questions::open_questions::page_url(state, &entry.id)
            .or_else(|| entry.url.clone())
        {
            Some(url) => json!({
                "type": "openResource",
                "id": entry.id,
                "page": { "url": url, "title": entry.title, "pageId": entry.id },
            }),
            None => json!({ "type": "openResource", "id": entry.id }),
        };
        let row = json!({ "pageId": entry.id, "title": entry.title, "open": open, "showInChat": Value::Null });
        out.push((at, recent_row(at, &row, now_ms)));
    }
    out
}

/// Takes the statuses out of the dock's rows: what is left (the asks), the unread statuses as the
/// section's rows (newest first), and the opened ones as Recent rows within Recent's day.
#[allow(clippy::type_complexity)]
pub fn split(
    state: &ChatState,
    context: &ChatContext,
    rows: Vec<(bool, i64, Value)>,
) -> (
    Vec<(bool, i64, Value)>,
    Vec<(i64, Value)>,
    Vec<(i64, Value)>,
) {
    let now_ms = context.now_millis();
    let mut asks = Vec::new();
    let mut unread = Vec::new();
    let mut opened = Vec::new();
    for (sinks, at, row) in rows {
        if !is_status(&row) {
            asks.push((sinks, at, row));
        } else if row["opened"] == true {
            if now_ms - at <= super::recent_answers::RECENT_KEPT_MS {
                opened.push((at, recent_row(at, &row, now_ms)));
            }
        } else {
            unread.push((at, status_row(state, context, at, row)));
        }
    }
    unread.sort_by(|left, right| right.0.cmp(&left.0));
    (asks, unread, opened)
}

/// The Statuses section: `{label, count, countLabel, folded, toggle, rows, shown, more,
/// markAllRead}`, `Null` with no unread status. The section draws the first `shown` of `rows`
/// ([`SHOWN`], or all after "N more"); `more` is `null` when they all fit.
pub fn section(state: &ChatState, statuses: &[Value]) -> Value {
    if statuses.is_empty() {
        return Value::Null;
    }
    let panel = &state.extras.panels.inbox_statuses;
    let count = statuses.len();
    let hidden = count.saturating_sub(SHOWN);
    let all = panel.all && hidden > 0;
    let page_ids: Vec<&str> = statuses.iter().map(|row| text(row, "pageId")).collect();
    json!({
        "label": "Statuses",
        "count": count,
        // What a screen reader says for the section's header, and the header count's tooltip.
        "countLabel": if count == 1 { "1 status".to_string() } else { format!("{count} statuses") },
        "folded": panel.folded,
        "toggle": { "type": "inboxStatuses", "op": if panel.folded { "unfold" } else { "fold" } },
        // Every unread status, newest first; the section shows the first `shown` (Catch up goes
        // through them all).
        "rows": statuses,
        "shown": if all { count } else { SHOWN.min(count) },
        "more": if hidden == 0 {
            Value::Null
        } else {
            json!({
                "label": if all { "Show fewer".to_string() } else { format!("{hidden} more") },
                "expanded": all,
                "command": { "type": "inboxStatuses", "op": if all { "fewer" } else { "all" } },
            })
        },
        "markAllRead": {
            "label": "Mark all read",
            "command": { "type": "markAllInboxRead", "pageIds": page_ids, "todoTags": [] },
        },
    })
}

/// `inboxStatuses {op}`: fold or unfold the section, show every status or the first few.
pub fn handle(state: &mut ChatState, params: &serde_json::Map<String, Value>) {
    let panel = &mut state.extras.panels.inbox_statuses;
    match params.get("op").and_then(Value::as_str).unwrap_or_default() {
        "fold" => panel.folded = true,
        "unfold" => panel.folded = false,
        "all" => panel.all = true,
        "fewer" => panel.all = false,
        _ => return,
    }
    state.core.request_publish();
}
