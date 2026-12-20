//! Catch up: going through the Inbox one card at a time. First every unread status under Finished
//! (a Live page that asks nothing, or a to-do style status, `inbox_statuses`), one card each: Read
//! (a swipe right, →) marks it seen and Later (a swipe left, ←) keeps it in the Inbox, each with
//! Undo. Then a pause card with what was read and kept and how many pings wait, with Go to the
//! pings or Stop here. Then each ping (an ask, a to-do, a decision, an approval, a finished line of
//! work) shows in the card, a page as itself and any other with its floating card's content and
//! buttons; answering it moves on by itself. The end card counts what was read, answered and kept,
//! lists what was kept, and closes itself two seconds after it shows.
//!
//! Where it stands is worked out from the Inbox each time, not stored step by step: the session
//! keeps what it started with and what the reader pressed, and a status read or an ask answered
//! anywhere else (another computer, the phone, the chat) simply drops out of what is left.
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User, on the Catch up mockups (swipe through statuses): a Catch up button in the Inbox header,
//! there even while the Inbox is folded and covering the asks too (Q649 B); one card per status
//! (Q650 A); right reads, left keeps for later, with Undo (Q651 A); a pause card between the last
//! status and the first ask with Go to the asks or Stop here (Q652 A); an ask opens full size with
//! a thin Catch up strip (Q653 A); the end shows what was read, answered and kept, with the kept
//! ones listed (Q654 A), and "close after 2 seconds of showing".
//! CDXC:Coordinators 2026-12-10 DECISION: User, asked "for the catch up i want to show it in a
//! better way" and shown six places, picked Q1146 A "Inbox bar play button": `catchUpButton` is a
//! small ▶ with its `count` (statuses and asks) in the Inbox bar, before ⋯, there open or folded,
//! on desktop, web and phone. Supersedes Q649 B's wide button and Q776 C's first row of the open
//! Inbox and ⋯ menu item (moved there because the wide button took too much of the bar).
//! CDXC:Coordinators 2026-12-08 DECISION: User, of the Catch up card docked above the Inbox: "please
//! show this catch up in the center of the screen instead of what you're showing also we need to
//! show the cards for next previews top of the bar of live pages", and of "Open page" sending the
//! page to a new tab: "this is not good". The run draws centered over the window, a Live page (a
//! status, or an ask that is a page) shows as itself inside it, large, to read and answer there, and
//! a strip of the next cards (`queue`) runs along its top, the current one marked; clicking one
//! jumps to it (`jump`). Popping the page out into its own window stays as a secondary button.
//! CDXC:Coordinators 2026-12-09 DECISION: User, of the centered card: "doesn't work right now,
//! sometimes big sometimes small and it doesn't show the actions easily at the bottom like it should
//! (snooze, etc)", picking Q1008 B "List and card": one card of a fixed size for every step, the
//! list of everything the run goes through beside it (`list`: current, left, read, answered,
//! later, snoozed, not needed), every ask drawn inside the card (`ask.row`; no separate panel), and
//! a bar fixed at the card's bottom with Later, Snooze, Not needed (`ask.snooze`, `ask.dismiss`,
//! both noted through `settle`), Pop out and the card's next step. The phone keeps its full screen
//! card with the same bar and no list. Supersedes the 2026-12-08 strip along the top and Q653 A's
//! ask opened in its own panel.
//! SEE-ALSO: apps/desktop/src/app/native_chat/inbox_catch_up.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/InboxCatchUp.tsx (the phone).

use serde_json::{json, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};

/// How long the end card shows before Catch up closes by itself (the user's note on Q654).
pub const END_CLOSES_AFTER_MS: u64 = 2_000;

/// The most next cards the strip along the run's top lists; `queueMore` counts the rest.
pub const QUEUE_SHOWN: usize = 12;

/// One Catch up run in this chat, while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CatchUpState {
    pub open: bool,
    /// The unread statuses when it started, newest first: `(page id, thread name)`.
    pub statuses: Vec<(String, String)>,
    /// The asks when it started (dock row keys), in the Inbox's order.
    pub asks: Vec<String>,
    /// Statuses marked read here, with the name their Seen was recorded under (for Undo).
    pub read: Vec<(String, String)>,
    /// Statuses kept for later.
    pub later: Vec<String>,
    /// Asks kept for later.
    pub kept: Vec<String>,
    /// Go to the asks was pressed (or there were no statuses to begin with).
    pub asks_started: bool,
    /// The last Read or Later, which Undo takes back: `(page id, read, page title)`.
    pub last: Option<(String, bool, String)>,
    /// The rows of everything kept, as they read when kept, for the end card's list.
    pub kept_rows: Vec<Value>,
    /// The asks that were open when it started and are gone now (answered) are counted from
    /// `asks`; this counts how many asks it opened, so the end says "answered" only for those.
    pub opened_asks: Vec<String>,
    /// Everything it started with, in that order, for the list beside the card: `(id, kind,
    /// title, thread, page)`. Kept so a card read or answered keeps its line.
    pub order: Vec<(String, String, String, String, bool)>,
    /// Asks snoozed or marked Not needed from the card's bar, with which (`snoozed`, `dismissed`).
    pub settled: Vec<(String, String)>,
    /// The list's Done section is open (`showRead`), showing what was gone through.
    pub show_read: bool,
    /// Every row it started with as it read then (a status's row by page id, an ask's dock row by
    /// key), so the card it is on can still be drawn after its agent retires or replaces it.
    pub rows: Vec<(String, Value)>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// The dock rows Catch up goes through: every ping still open in the Inbox (asks, to-dos,
/// decisions, approvals, finished lines of work), not one already settled.
///
/// CDXC:Coordinators 2026-12-15 DECISION:
/// User (W510): "The catch up only shows pages, it should also show all other things in the
/// pings/finished please (even the floating card ones should be shown there pls". Catch up walks
/// every row of Pings, approvals and rows that need no answer included, and every status under
/// Finished, to-do style ones included ([`caught_up_statuses`]); a row that is not a page draws
/// with its floating card's content and buttons. Supersedes the 2026-12-06 rule that walked only
/// the statuses that are pages and left approvals to their cards. Suggestions keep their own
/// section and are not walked.
fn ask_rows(rows: &[Value]) -> Vec<&Value> {
    rows.iter()
        .filter(|row| row["settled"] != true && !text(row, "key").is_empty())
        .collect()
}

/// A status's id in the run: its page's id, or a to-do style status's row key
/// (`status-note:<id>`).
fn status_id(row: &Value) -> &str {
    match text(row, "pageId") {
        "" => text(row, "key"),
        page => page,
    }
}

/// The to-do style status a run id names (`status-note:<id>`), if it is one.
fn note_status_id(id: &str) -> Option<&str> {
    id.strip_prefix("status-note:")
}

/// The statuses Catch up goes through: everything under Finished, its pages and its to-do style
/// statuses, newest first as the Inbox lists them.
pub fn caught_up_statuses(statuses: &[Value]) -> Vec<Value> {
    statuses
        .iter()
        .filter(|row| super::inbox_statuses::kind_of(row) == "finished")
        .filter(|row| !status_id(row).is_empty())
        .cloned()
        .collect()
}

/// The Inbox bar's Catch up button (▶ and its `count`), `null` when there is nothing to go through. Its
/// `besidePanel` is the same button for an Inbox beside the docked Work panel: it counts and walks
/// only the asks the panel does not list (`work_panel::lists_inbox_row`), `null` when that leaves
/// nothing; a renderer without a docked panel ignores it.
pub fn button(rows: &[Value], statuses: &[Value]) -> Value {
    let mut out = button_for(rows, statuses, false);
    if out.is_object() {
        let own: Vec<Value> = rows
            .iter()
            .filter(|row| !super::work_panel::lists_inbox_row(row))
            .cloned()
            .collect();
        out["besidePanel"] = button_for(&own, statuses, true);
    }
    out
}

fn button_for(rows: &[Value], statuses: &[Value], beside_panel: bool) -> Value {
    let asks = ask_rows(rows).len();
    if asks == 0 && statuses.is_empty() {
        return Value::Null;
    }
    let command = if beside_panel {
        json!({ "type": "inboxCatchUp", "op": "start", "besidePanel": true })
    } else {
        json!({ "type": "inboxCatchUp", "op": "start" })
    };
    json!({
        "label": "Catch up",
        "count": statuses.len() + asks,
        "hint": match (statuses.len(), asks) {
            (0, asks) => plural(asks, "ping", "pings"),
            (statuses, 0) => plural(statuses, "status", "statuses"),
            (statuses, asks) => format!("{}, {}", plural(statuses, "status", "statuses"), plural(asks, "ping", "pings")),
        },
        "command": command,
    })
}

/// Where the run stands, worked out from the Inbox as it is now.
struct Now<'a> {
    /// The statuses still to go through, in order.
    statuses_left: Vec<&'a (String, String)>,
    /// The asks still to go through (still in the Inbox, not kept), in order, with their rows.
    asks_left: Vec<&'a Value>,
    /// The asks it started with that left the Inbox (answered or dismissed).
    answered: usize,
    /// The card the run is on is a page its agent retired or replaced since (the first of
    /// `statuses_left` or `asks_left`, drawn from the row it started with).
    gone: bool,
}

/// The pages their agents retired or replaced, lower case (gxserver's `retiredPageIds`).
fn retired_ids(state: &ChatState) -> std::collections::BTreeSet<String> {
    state
        .session
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect()
}

/// The row the run started with for `id` (a status's page id or an ask's key).
fn started_row<'a>(run: &'a CatchUpState, id: &str) -> Option<&'a Value> {
    run.rows
        .iter()
        .find(|(known, _)| known == id)
        .map(|(_, row)| row)
}

/// CDXC:Coordinators 2026-12-10 DECISION:
/// Issue #1549 (the user's brief W280): "When the user is reading a Live page and it gets retired or
/// replaced, keep it in view, marked "Retired" or "Replaced" (with a way to open the new one),
/// instead of it vanishing." Catch up worked out its card from what is still in the Inbox, so an
/// agent's `ghostex page retire` (or a newer copy) took the page being read away and the run jumped
/// to the next card on its own. The card the run is on stays, drawn from the row it started with,
/// until the reader moves on (Read, Later, Next or Stop); retired cards it has not reached yet still
/// drop out, and a status read or an ask answered anywhere else still moves on as before.
fn now<'a>(
    run: &'a CatchUpState,
    rows: &'a [Value],
    statuses: &[Value],
    retired: &std::collections::BTreeSet<String>,
) -> Now<'a> {
    let unread: std::collections::BTreeSet<&str> = statuses.iter().map(status_id).collect();
    let is_retired = |id: &str| retired.contains(&id.to_ascii_lowercase());
    let mut statuses_left: Vec<&(String, String)> = run
        .statuses
        .iter()
        .filter(|(id, _)| {
            (unread.contains(id.as_str()) || is_retired(id))
                && !run.later.contains(id)
                && !run.read.iter().any(|(read, _)| read == id)
        })
        .collect();
    let mut status_gone = false;
    let mut index = 0;
    statuses_left.retain(|(id, _)| {
        let keep = unread.contains(id.as_str()) || (index == 0 && started_row(run, id).is_some());
        if keep && index == 0 && !unread.contains(id.as_str()) {
            status_gone = true;
        }
        if keep {
            index += 1;
        }
        keep
    });
    let open = ask_rows(rows);
    let mut ask_gone = false;
    let mut asks_left: Vec<&Value> = Vec::new();
    for key in &run.asks {
        if run.kept.contains(key) || run.settled.iter().any(|(settled, _)| settled == key) {
            continue;
        }
        if let Some(row) = open
            .iter()
            .copied()
            .find(|row| text(row, "key") == key.as_str())
        {
            asks_left.push(row);
            continue;
        }
        // Only the first card can be one whose page was retired under the reader.
        if !asks_left.is_empty() || ask_gone {
            continue;
        }
        if let Some(row) =
            started_row(run, key).filter(|row| is_retired(text(&row["open"]["page"], "pageId")))
        {
            asks_left.push(row);
            ask_gone = true;
        }
    }
    // A retired card is kept only while it is the one shown: the first status while statuses are
    // the phase, the first ask once the asks started (`value` shows the pause card before that).
    if ask_gone && !run.asks_started {
        asks_left.remove(0);
        ask_gone = false;
    }
    let statuses_first = !run.asks_started || asks_left.is_empty();
    if status_gone && !statuses_first {
        statuses_left.remove(0);
        status_gone = false;
    }
    let gone = if statuses_first {
        status_gone
    } else {
        ask_gone
    };
    let answered = run
        .opened_asks
        .iter()
        .filter(|key| !run.kept.contains(key))
        .filter(|key| !run.settled.iter().any(|(settled, _)| settled == *key))
        .filter(|key| !open.iter().any(|row| text(row, "key") == key.as_str()))
        .filter(|key| {
            !(ask_gone
                && asks_left
                    .first()
                    .is_some_and(|row| text(row, "key") == key.as_str()))
        })
        .count();
    Now {
        statuses_left,
        asks_left,
        answered,
        gone,
    }
}

/// What the card says when its page was taken back: Replaced, with Open newest, when this chat
/// knows a newer page from the same file; Retired otherwise (a page replaced from another file
/// says so itself, with its own Open newest, `visual_pages/theme.rs`).
fn gone_notice(state: &ChatState, page_id: &str) -> Value {
    let view = state.session.resource_index.view();
    let records = view.records();
    let retired = retired_ids(state);
    let newest = records
        .iter()
        .find(|entry| entry.id.eq_ignore_ascii_case(page_id))
        .and_then(|old| {
            old.source
                .clone()
                .filter(|source| !source.trim().is_empty())
        })
        .and_then(|source| {
            records
                .iter()
                .filter(|entry| {
                    entry.kind == "page"
                        && !entry.id.eq_ignore_ascii_case(page_id)
                        && entry.source.as_deref() == Some(source.as_str())
                        && !retired.contains(&entry.id.to_ascii_lowercase())
                })
                .max_by_key(|entry| entry.at_ms.unwrap_or(0))
        });
    match newest {
        Some(entry) => {
            let url = crate::questions::open_questions::page_url(state, &entry.id)
                .or_else(|| entry.url.clone());
            let command = match url {
                Some(url) => json!({
                    "type": "openResource",
                    "id": entry.id,
                    "page": { "url": url, "title": entry.title, "pageId": entry.id },
                }),
                None => json!({ "type": "openResource", "id": entry.id }),
            };
            json!({
                "label": "Replaced",
                "line": "A newer version replaced this page. It stays here until you move on.",
                "newest": { "label": "Open newest", "command": command },
            })
        }
        None => json!({
            "label": "Retired",
            "line": "Its agent took this page back. It stays here until you move on.",
            "newest": Value::Null,
        }),
    }
}

/// The open run as the renderers draw it, `null` while closed: `{phase, title, counts, progress,
/// close, card | pause | ask | end, undo}`. `phase` is `status`, `pause`, `ask` or `end`.
pub fn value(
    state: &ChatState,
    context: &ChatContext,
    rows: &[Value],
    statuses: &[Value],
) -> Value {
    let run = &state.extras.panels.inbox_catch_up;
    if !run.open {
        return Value::Null;
    }
    let now = now(run, rows, statuses, &retired_ids(state));
    let close = json!({ "type": "inboxCatchUp", "op": "close" });
    let read = run.read.len();
    let later = run.later.len();
    // The progress bar: a segment per status, a gap, a segment per ask.
    let status_done = run.statuses.len() - now.statuses_left.len();
    let asks_done = run.asks.len() - now.asks_left.len();
    let mut progress: Vec<Value> = (0..run.statuses.len())
        .map(|index| json!({ "kind": "status", "done": index < status_done }))
        .collect();
    progress.extend(
        (0..run.asks.len()).map(|index| json!({ "kind": "ask", "done": index < asks_done })),
    );
    let undo = run.last.as_ref().map_or(Value::Null, |(_, was_read, name)| {
        json!({
            "label": if *was_read { format!("{name} read") } else { format!("{name} kept for later") },
            "command": { "type": "inboxCatchUp", "op": "undo" },
        })
    });
    let mut out = json!({
        "title": "Catch up",
        "close": close,
        "progress": progress,
        "undo": undo,
        "statusesSplit": run.statuses.len(),
    });
    out["queue"] = json!(queue(run, &now, statuses));
    let list = list(run, &now);
    out["listView"] = list_view(run, &list);
    out["list"] = json!(list);
    out["queueMore"] =
        json!((now.statuses_left.len() + now.asks_left.len()).saturating_sub(QUEUE_SHOWN));
    // Statuses first, unless the reader went to the asks (Go to the asks, or a jump to an ask):
    // then the statuses still unread come back once the asks are through.
    if !run.asks_started || now.asks_left.is_empty() {
        if let Some((id, thread)) = now.statuses_left.first() {
            let row = statuses
                .iter()
                .find(|row| status_id(row) == id.as_str())
                .or_else(|| started_row(run, id))
                .cloned()
                .unwrap_or(Value::Null);
            let from_thread = run
                .statuses
                .iter()
                .filter(|(_, other)| !thread.is_empty() && other == thread)
                .count();
            let place = run
                .statuses
                .iter()
                .filter(|(_, other)| other == thread)
                .position(|(other, _)| other == id)
                .unwrap_or(0)
                + 1;
            out["phase"] = json!("status");
            out["counts"] = json!(match (now.statuses_left.len(), now.asks_left.len()) {
                (statuses, 0) => plural(statuses, "status", "statuses"),
                (statuses, asks) => format!(
                    "{}, {}",
                    plural(statuses, "status", "statuses"),
                    plural(asks, "ping", "pings")
                ),
            });
            let note = note_status_id(id).is_some();
            out["card"] = json!({
                // A to-do style status (`note`) has no page: it draws its floating card's content
                // from `row`, whose Seen is the bar's Read.
                "pageId": if note { "" } else { id.as_str() },
                "id": id,
                "note": note,
                "row": if note { row.clone() } else { Value::Null },
                "thread": thread,
                "place": if from_thread > 1 { format!("{place} of {from_thread} from this thread") } else { String::new() },
                "title": row["title"],
                "sent": format!("Status, sent {}", text(&row, "sent")),
                "open": row["open"],
                "read": { "type": "inboxCatchUp", "op": "read" },
                "later": { "type": "inboxCatchUp", "op": "later" },
                "readLabel": "Read",
                "laterLabel": "Later",
                "openLabel": "Pop out",
                "hint": "Swipe right to read, left for later",
                // Its agent retired or replaced it while it was open here (#1549).
                "gone": if now.gone { gone_notice(state, id) } else { Value::Null },
            });
            return out;
        }
        if !run.asks_started && !run.statuses.is_empty() && !now.asks_left.is_empty() {
            out["phase"] = json!("pause");
            out["counts"] = json!(plural(now.asks_left.len(), "ping", "pings"));
            out["pause"] = json!({
                "title": "Statuses done",
                "chips": chips(&[(read, "read"), (later, "for later")]),
                "line": if now.asks_left.len() == 1 {
                    "1 ping waits for you.".to_string()
                } else {
                    format!("{} pings wait for you.", now.asks_left.len())
                },
                "go": { "label": "Go to the pings", "command": { "type": "inboxCatchUp", "op": "asks" } },
                "stop": { "label": "Stop here", "command": close },
            });
            return out;
        }
    }
    if let Some(row) = now.asks_left.first() {
        let key = text(row, "key");
        // Its page was retired or replaced while it was open here (#1549): it stays until Next,
        // and the row's own Snooze and Not needed have nothing left to act on.
        let gone = now.gone;
        // Counted by how many are through, so an ask jumped to reads as the next one.
        let place = asks_done + 1;
        out["phase"] = json!("ask");
        out["counts"] = json!(format!("Ping {place} of {}", run.asks.len()));
        out["ask"] = json!({
            "key": key,
            "title": row["title"],
            // What opens it full size: a page opens as itself (`open`), any other ask in the
            // Inbox's own ask panel (`panel`, the dock row's key). `seq` changes with each new ask, so a renderer opens
            // each one once.
            "open": row["open"],
            "panel": if row["open"]["page"]["url"].is_string() { Value::Null } else { json!(key) },
            "seq": format!("{place}:{key}"),
            "openLabel": "Pop out",
            "later": if gone {
                json!({ "label": "Next", "command": { "type": "inboxCatchUp", "op": "pass", "key": key } })
            } else {
                json!({ "label": "Later", "command": { "type": "inboxCatchUp", "op": "askLater", "key": key } })
            },
            "stop": { "label": "Stop", "command": close },
            "gone": if gone { gone_notice(state, text(&row["open"]["page"], "pageId")) } else { Value::Null },
            // The bar's Snooze lengths and Not needed (or Dismiss), each noted by the run first.
            "snooze": row["snooze"].as_array().filter(|_| !gone).map(|lengths| {
                lengths
                    .iter()
                    .map(|length| json!({
                        "label": length["label"],
                        "command": { "type": "inboxCatchUp", "op": "settle", "key": key, "how": "snoozed", "command": length["command"] },
                    }))
                    .collect::<Vec<_>>()
            }),
            "dismiss": if row["dismiss"].is_object() && !gone {
                json!({
                    "label": row["dismissLabel"],
                    "command": { "type": "inboxCatchUp", "op": "settle", "key": key, "how": "dismissed", "command": row["dismiss"] },
                })
            } else {
                Value::Null
            },
            // The Inbox row itself, so an ask that is not a page draws inside the card: its
            // details and its answer buttons.
            "row": row,
        });
        return out;
    }
    let answered = now.answered;
    let mut kept_rows = run.kept_rows.clone();
    kept_rows.retain(|kept| {
        let id = text(kept, "id");
        statuses.iter().any(|row| status_id(row) == id)
            || rows.iter().any(|row| text(row, "key") == id)
    });
    for kept in &mut kept_rows {
        // The age as it reads now.
        if let Some(at) = kept["at"].as_i64() {
            kept["age"] = if kept["kind"] == "status" {
                json!(super::inbox_statuses::sent_label(at, context))
            } else {
                json!(crate::transcript::message_time::age_label(
                    context.now_millis(),
                    at
                ))
            };
        }
    }
    out["phase"] = json!("end");
    out["counts"] = json!("Done");
    out["undo"] = Value::Null;
    out["end"] = json!({
        "title": "All caught up",
        "chips": chips(&[
            (read, "read"),
            (answered, "answered"),
            (later + run.kept.len(), "for later"),
            (run.settled.iter().filter(|(_, how)| how == "snoozed").count(), "snoozed"),
            (run.settled.iter().filter(|(_, how)| how == "dismissed").count(), "not needed"),
        ]),
        "kept": kept_rows,
        "note": if run.later.is_empty() && run.kept.is_empty() { "" } else { "Kept for later. They stay in your Inbox." },
        "back": { "label": "Back to the chat", "command": close },
        "closeAfterMs": END_CLOSES_AFTER_MS,
    });
    out
}

/// The strip of cards along the run's top: what is left, in the order it comes, the current one
/// marked, each jumping there when clicked. Statuses come first while they are the phase.
fn queue(run: &CatchUpState, now: &Now, statuses: &[Value]) -> Vec<Value> {
    let status_items = now.statuses_left.iter().map(|(id, thread)| {
        let row = statuses
            .iter()
            .find(|row| status_id(row) == id.as_str())
            .or_else(|| started_row(run, id))
            .cloned()
            .unwrap_or(Value::Null);
        json!({
            "id": id,
            "kind": "status",
            "label": "Status",
            "title": row["title"],
            "thread": thread,
            "page": note_status_id(id).is_none(),
            "command": { "type": "inboxCatchUp", "op": "jump", "id": id },
        })
    });
    let ask_items = now.asks_left.iter().map(|row| {
        let key = text(row, "key");
        json!({
            "id": key,
            "kind": if row["needs"] == true { "ask" } else { "ping" },
            "label": "Ping",
            "title": row["title"],
            "thread": row["thread"],
            "page": row["open"]["page"]["url"].is_string(),
            "command": { "type": "inboxCatchUp", "op": "jump", "id": key },
        })
    });
    let statuses_first = !run.asks_started || now.asks_left.is_empty();
    let pause = !run.asks_started && now.statuses_left.is_empty();
    let items: Vec<Value> = if statuses_first {
        status_items.chain(ask_items).collect()
    } else {
        ask_items.chain(status_items).collect()
    };
    items
        .into_iter()
        .take(QUEUE_SHOWN)
        .enumerate()
        .map(|(index, mut item)| {
            item["current"] = json!(index == 0 && !pause);
            item
        })
        .collect()
}

/// The list beside the card (Q1008 B): everything the run started with, in that order, each
/// `current`, `left` (a jump), `read`, `answered`, `later`, `snoozed` or `dismissed`.
fn list(run: &CatchUpState, now: &Now) -> Vec<Value> {
    let statuses_first = !run.asks_started || now.asks_left.is_empty();
    let pause = !run.asks_started && now.statuses_left.is_empty() && !now.asks_left.is_empty();
    let current_status = (statuses_first && !pause)
        .then(|| now.statuses_left.first().map(|(id, _)| id.as_str()))
        .flatten();
    let current_ask = (current_status.is_none() && !pause)
        .then(|| now.asks_left.first().map(|row| text(row, "key")))
        .flatten();
    run.order
        .iter()
        .map(|(id, kind, title, thread, page)| {
            let state = if kind == "status" {
                if current_status == Some(id.as_str()) {
                    "current"
                } else if now.statuses_left.iter().any(|(left, _)| left == id) {
                    "left"
                } else if run.later.contains(id) {
                    "later"
                } else {
                    "read"
                }
            } else if current_ask == Some(id.as_str()) {
                "current"
            } else if run.kept.contains(id) {
                "later"
            } else if now
                .asks_left
                .iter()
                .any(|row| text(row, "key") == id.as_str())
            {
                "left"
            } else if let Some((_, how)) = run.settled.iter().find(|(settled, _)| settled == id) {
                how.as_str()
            } else {
                "answered"
            };
            json!({
                "id": id,
                "kind": kind,
                "title": title,
                "thread": thread,
                "page": page,
                "state": state,
                "command": if state == "left" {
                    json!({ "type": "inboxCatchUp", "op": "jump", "id": id })
                } else {
                    Value::Null
                },
            })
        })
        .collect()
}

/// CDXC:Coordinators 2026-12-10 DECISION:
/// The user found the list crowded (two lines a row, then a capital-letter label over nearly every
/// card) and disliked that answered items stayed in it. Their final pick (Q1207 A, superseding
/// Q1179's labelled cards): plain one-line rows "but please show the icon for each one", and "show
/// ones that are related together with space above and below them while others that aren't related
/// show with normal spacing". Read items stay hidden behind a toggle (Q1180). So the list is the
/// items still to go through, grouped by thread in the order a thread first comes (renderers set a
/// group of two or more apart with space, no label), and a folded Done section with everything
/// gone through (read, answered, kept for later, snoozed, not needed), faded once opened.
fn list_view(run: &CatchUpState, list: &[Value]) -> Value {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    let mut done = Vec::new();
    for item in list {
        if !matches!(text(item, "state"), "current" | "left") {
            done.push(item.clone());
            continue;
        }
        let thread = text(item, "thread").to_string();
        match groups.iter_mut().find(|(name, _)| *name == thread) {
            Some((_, items)) => items.push(item.clone()),
            None => groups.push((thread, vec![item.clone()])),
        }
    }
    json!({
        "groups": groups
            .into_iter()
            .map(|(thread, items)| json!({ "thread": thread, "items": items }))
            .collect::<Vec<_>>(),
        "done": if done.is_empty() {
            Value::Null
        } else {
            json!({
                "label": "Done",
                "count": done.len(),
                "shown": run.show_read,
                "toggle": if run.show_read { "Hide" } else { "Show" },
                "command": { "type": "inboxCatchUp", "op": "showRead" },
                "items": if run.show_read { json!(done) } else { json!([]) },
            })
        },
    })
}

fn chips(counts: &[(usize, &str)]) -> Value {
    json!(counts
        .iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, label)| json!({ "count": count, "label": label }))
        .collect::<Vec<_>>())
}

/// `inboxCatchUp {op}`: `start`, `read`, `later`, `undo`, `asks` (Go to the asks), `askLater {key}`,
/// `opened {key}` (a renderer opened that ask), `pass {key}` (Next on an ask whose page was retired), `showRead` (fold or open the list's Done section), `jump {id}` (a card in the strip: a status's page
/// id or an ask's key comes next) and `close`.
pub fn handle(
    state: &mut ChatState,
    context: &ChatContext,
    params: &serde_json::Map<String, Value>,
) -> Vec<Effect> {
    let field = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let op = field("op");
    if op == "start" {
        let dock = super::work_cards::dock(state, context);
        let rows: Vec<Value> = dock["rows"].as_array().cloned().unwrap_or_default();
        let status_rows: Vec<Value> = caught_up_statuses(
            dock["statuses"]["rows"]
                .as_array()
                .map_or(&[][..], Vec::as_slice),
        );
        let statuses: Vec<(String, String)> = status_rows
            .iter()
            .map(|row| (status_id(row).to_string(), text(row, "thread").to_string()))
            .collect();
        // Started beside the docked Work panel, it walks only the asks the Inbox shows there.
        let beside_panel = params.get("besidePanel").and_then(Value::as_bool) == Some(true);
        let walked: Vec<&Value> = ask_rows(&rows)
            .into_iter()
            .filter(|row| !beside_panel || !super::work_panel::lists_inbox_row(row))
            .collect();
        let asks: Vec<String> = walked
            .iter()
            .map(|row| text(row, "key").to_string())
            .collect();
        let mut order: Vec<(String, String, String, String, bool)> = statuses
            .iter()
            .map(|(id, thread)| {
                let title = status_rows
                    .iter()
                    .find(|row| status_id(row) == id.as_str())
                    .map(|row| text(row, "title").to_string())
                    .unwrap_or_default();
                (
                    id.clone(),
                    "status".to_string(),
                    title,
                    thread.clone(),
                    note_status_id(id).is_none(),
                )
            })
            .collect();
        order.extend(walked.iter().map(|row| {
            (
                text(row, "key").to_string(),
                if row["needs"] == true { "ask" } else { "ping" }.to_string(),
                text(row, "title").to_string(),
                text(row, "thread").to_string(),
                row["open"]["page"]["url"].is_string(),
            )
        }));
        let mut started: Vec<(String, Value)> = status_rows
            .iter()
            .map(|row| (status_id(row).to_string(), row.clone()))
            .collect();
        started.extend(
            walked
                .iter()
                .map(|row| (text(row, "key").to_string(), (*row).clone())),
        );
        state.extras.panels.inbox_catch_up = CatchUpState {
            open: true,
            asks_started: statuses.is_empty(),
            statuses,
            asks,
            order,
            rows: started,
            ..CatchUpState::default()
        };
        state.core.request_publish();
        return Vec::new();
    }
    if !state.extras.panels.inbox_catch_up.open {
        return Vec::new();
    }
    let mut effects = Vec::new();
    match op.as_str() {
        "close" => state.extras.panels.inbox_catch_up = CatchUpState::default(),
        "asks" => state.extras.panels.inbox_catch_up.asks_started = true,
        "showRead" => {
            let run = &mut state.extras.panels.inbox_catch_up;
            run.show_read = !run.show_read;
        }
        "read" | "later" => {
            let dock = super::work_cards::dock(state, context);
            let rows: Vec<Value> = dock["rows"].as_array().cloned().unwrap_or_default();
            let statuses: Vec<Value> = dock["statuses"]["rows"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let run = &state.extras.panels.inbox_catch_up;
            let Some((id, _)) = now(run, &rows, &statuses, &retired_ids(state))
                .statuses_left
                .first()
                .map(|entry| (*entry).clone())
            else {
                return Vec::new();
            };
            let title = statuses
                .iter()
                .find(|row| status_id(row) == id.as_str())
                .or_else(|| started_row(&state.extras.panels.inbox_catch_up, &id))
                .map(|row| text(row, "title").to_string())
                .unwrap_or_default();
            if op == "read" && note_status_id(&id).is_some() {
                // A to-do style status: its Seen, as its floating card's Seen marks it.
                let request_id = state.core.allocate_request_id();
                let note = note_status_id(&id).unwrap_or_default().to_string();
                effects.extend(super::inbox_statuses::mark_note_seen(
                    state, &note, true, request_id,
                ));
                let run = &mut state.extras.panels.inbox_catch_up;
                run.read.push((id.clone(), String::new()));
                run.last = Some((id, true, title));
            } else if op == "read" {
                let (sent, cleared) = crate::questions::later::mark_seen(state, &[id.as_str()]);
                effects.extend(sent);
                let name = cleared
                    .into_iter()
                    .find(|(cleared, _)| cleared.eq_ignore_ascii_case(&id))
                    .map(|(_, name)| name)
                    .unwrap_or_default();
                let run = &mut state.extras.panels.inbox_catch_up;
                run.read.push((id.clone(), name));
                run.last = Some((id, true, title));
            } else {
                let kept = statuses
                    .iter()
                    .find(|row| status_id(row) == id.as_str())
                    .map(|row| {
                        json!({ "id": id, "kind": "status", "title": row["title"], "at": row["at"] })
                    });
                let run = &mut state.extras.panels.inbox_catch_up;
                run.later.push(id.clone());
                run.kept_rows.extend(kept);
                run.last = Some((id, false, title));
            }
        }
        "undo" => {
            let Some((id, was_read, _)) = state.extras.panels.inbox_catch_up.last.take() else {
                return Vec::new();
            };
            let run = &mut state.extras.panels.inbox_catch_up;
            if was_read {
                let name = run
                    .read
                    .iter()
                    .position(|(read, _)| *read == id)
                    .map(|at| run.read.remove(at).1);
                if let Some(note) = note_status_id(&id).map(str::to_string) {
                    let request_id = state.core.allocate_request_id();
                    effects.extend(super::inbox_statuses::mark_note_seen(
                        state, &note, false, request_id,
                    ));
                } else {
                    effects.extend(crate::questions::later::restore(
                        state,
                        &id,
                        name.as_deref(),
                    ));
                }
            } else {
                run.later.retain(|later| *later != id);
                run.kept_rows.retain(|row| text(row, "id") != id.as_str());
            }
        }
        "askLater" => {
            let key = field("key");
            if key.is_empty() {
                return Vec::new();
            }
            let dock = super::work_cards::dock(state, context);
            let kept = dock["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| text(row, "key") == key.as_str())
                .map(|row| {
                    json!({ "id": key, "kind": "ask", "askKind": row["kind"], "title": row["title"], "at": row["at"], "age": row["age"] })
                });
            let run = &mut state.extras.panels.inbox_catch_up;
            if !run.kept.contains(&key) {
                run.kept.push(key);
                run.kept_rows.extend(kept);
            }
        }
        "jump" => {
            let id = field("id");
            let run = &mut state.extras.panels.inbox_catch_up;
            if let Some(at) = run.statuses.iter().position(|(status, _)| *status == id) {
                let entry = run.statuses.remove(at);
                run.statuses.insert(0, entry);
                run.asks_started = false;
            } else if let Some(at) = run.asks.iter().position(|ask| *ask == id) {
                let key = run.asks.remove(at);
                run.asks.insert(0, key);
                run.asks_started = true;
            } else {
                return Vec::new();
            }
        }
        // Snooze or Not needed from the card's bar: noted so the list says so (not "answered"),
        // then the row's own command runs as it would from the Inbox.
        "settle" => {
            let key = field("key");
            let how = field("how");
            let Some(command) = params.get("command").cloned().and_then(|command| {
                serde_json::from_value::<crate::action::UserAction>(command).ok()
            }) else {
                return Vec::new();
            };
            let run = &mut state.extras.panels.inbox_catch_up;
            if !key.is_empty() && !run.settled.iter().any(|(settled, _)| *settled == key) {
                run.settled.push((key, how));
            }
            effects.extend(crate::dispatch::actions::dispatch(state, &command, context));
        }
        // Next on an ask whose page its agent retired or replaced while it was open here (#1549):
        // the run goes on, and the list counts it with what was not needed.
        "pass" => {
            let key = field("key");
            let run = &mut state.extras.panels.inbox_catch_up;
            if !key.is_empty() && !run.settled.iter().any(|(settled, _)| *settled == key) {
                run.settled.push((key, "dismissed".to_string()));
            }
        }
        "opened" => {
            let key = field("key");
            let run = &mut state.extras.panels.inbox_catch_up;
            if !key.is_empty() && !run.opened_asks.contains(&key) {
                run.opened_asks.push(key);
            }
        }
        _ => return Vec::new(),
    }
    state.core.request_publish();
    effects
}
