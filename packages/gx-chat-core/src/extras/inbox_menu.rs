//! The ⋯ (and right-click, and long-press) menu of an Inbox row: one list for every section, client
//! and card, so an action has the same name and place everywhere. A row says which actions it takes
//! by its own fields (`reply`, `dismiss`, …); this puts them in order under their headings, and the
//! renderers look each one's command up in the row again by its `action`.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User: "pls give me the same 3 dots menu that i have for pings for the review ... make
//! withdraw/dismiss/ask for changes/reference in chat/copy reference/reply more cohesive it seems
//! like so many ways to do similar thing". On the options page they picked B, one sorted menu, with
//! these rows. Pings: Reply, Ask for changes, Mark answered, Snooze, Dismiss, Show in chat, Copy
//! reference. Review: Reply, Snooze, Seen, Copy reference (Merge and Dismiss on what waits for a merge). Withdraw page, Not needed and
//! Nothing to check are Dismiss now; Reference in chat and Copy as Markdown are left out of the Inbox
//! (supersedes the 2026-11-13 decision that asked for Copy as Markdown in this menu, the 2026-11-25
//! Q4918 word Not needed, and the W770 row Withdraw page of 2026-12-21).
//! For agents (2026-12-26) shows a finished item's links and numbers on its card; the user's
//! decision is at `inbox_statuses.rs` `words_of`.
//! A row under Recent has its own list since 2026-12-28 (`recent_menu.rs`, with the user's words).
//! SEE-ALSO: apps/desktop/src/app/native_chat/work_cards/row_parts.rs (`row_menu`),
//! apps/mobile/app/src/chat/native/cards/workItemParts.tsx (`workMenuRows`), page_menu.rs (the rows of a Live page, which stand
//! last under Use elsewhere),
//! packages/gx-core/src/menu_letters.rs (the letters).

use serde_json::{json, Value};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Shows or hides the row's `detailsBody` on its card.
pub(super) const FOR_AGENTS: &str = "forAgents";
/// Dismisses a suggestion with the user's reason (`suggestion_reports::dismiss_why`).
pub(super) const DISMISS_WHY: &str = "dismissWhy";

/// First in every menu: the chat that sent the row, by name (`inbox_sender.rs` has the user's words).
fn sender_entry(row: &Value) -> Option<Value> {
    if !row["openThread"].is_object() {
        return None;
    }
    // The same words as in the Inbox of every project (native_inbox/sender.rs `menu_row`).
    let label = format!("Go to {}", text(&row["sender"], "title"));
    let mut sender = entry("openThread", &label);
    // Its label holds a name, which the shared list of letters can't know.
    sender["letter"] = json!("g");
    Some(sender)
}

/// Changes a suggestion's rating (`suggestion_rating.rs`); its choices are the row's `rate`.
pub(super) const RATE: &str = "rate";

fn entry(action: &str, label: &str) -> Value {
    json!({ "action": action, "label": label })
}

fn for_agents(row: &Value) -> Option<Value> {
    (!text(row, "detailsBody").is_empty()).then(|| entry(FOR_AGENTS, "For agents"))
}

/// Puts `menu` on each of `rows`: `[{heading, label} | {action, label}]`.
pub(super) fn add(rows: &mut [Value]) {
    for row in rows {
        let sender = sender_entry(row).into_iter();
        row["menu"] = json!(sender.chain(rows_of(row)).collect::<Vec<_>>());
    }
}

fn rows_of(row: &Value) -> Vec<Value> {
    let (mut answer, page) = super::page_menu::row_entries(row);
    if row[RATE].is_array() {
        answer.push(entry(RATE, ghostex_gx_protocol::suggestion_ratings::MENU));
    }
    if matches!(text(row, "kind"), "answered" | "finished" | "withdrawnPage") {
        return recent_rows_of(row, answer, page);
    }
    let review = super::inbox_review::is_review(row);
    let has = |key: &str| row[key].is_object();
    let mut tell = Vec::new();
    if super::inbox_review::merges(row) {
        tell.push(entry("approve", text(&row["review"]["approve"], "label")));
    }
    if has("reply") {
        tell.push(entry("reply", "Reply\u{2026}"));
    }
    if has("askForChanges") && !review {
        tell.push(entry("askForChanges", "Ask for changes\u{2026}"));
    }
    if has("markAnswered") {
        tell.push(entry("markAnswered", "Mark answered"));
    }
    let mut off = Vec::new();
    if has("unsnooze") {
        off.push(entry("unsnooze", "Bring back"));
    } else if row["snooze"].is_array() {
        off.push(entry("snooze", "Snooze"));
    }
    // What is finished or to look at is Seen. A suggestion is dismissed, and so is what waits for a
    // merge: nothing of it is approved.
    if has("seen") {
        off.push(
            if super::inbox_review::merges(row) || text(row, "noteKind") == "suggestion" {
                entry("seen", "Discard")
            } else {
                entry("seen", "Seen")
            },
        );
        if has(DISMISS_WHY) {
            off.push(entry(DISMISS_WHY, "Discard and say why\u{2026}"));
        }
    } else if has("dismiss") {
        let label = Some(text(row, "dismissLabel"))
            .filter(|label| !label.is_empty())
            .unwrap_or("Discard");
        off.push(entry("dismiss", label));
    }
    let mut elsewhere = Vec::new();
    if !text(row, "command").trim().is_empty() {
        elsewhere.push(entry("copyCommand", "Copy command"));
    }
    if has("showInChat") && !review {
        elsewhere.push(entry("showInChat", "Show in chat"));
    }
    if !page.is_empty() {
        elsewhere.extend(page);
    } else if !text(row, "reference").is_empty() || !text(row, "mention").is_empty() {
        elsewhere.push(entry("copyReference", "Copy reference"));
    }
    elsewhere.extend(for_agents(row));
    under_headings(
        answer,
        [
            ("Tell the agent", tell),
            ("Off my list", off),
            (super::page_menu::ELSEWHERE, elsewhere),
        ],
    )
}

/// A row under Recent: what `recent_menu.rs` put on it, in the open rows' order and words. One about
/// a page has the page's own rows too.
fn recent_rows_of(row: &Value, answer: Vec<Value>, page: Vec<Value>) -> Vec<Value> {
    let has = |action: &str| row[action].is_object();
    let mut tell = Vec::new();
    if has("replyTo") {
        let mut reply = entry("replyTo", text(row, "replyLabel"));
        // Its label holds a name, which the shared list of letters can't know.
        reply["letter"] = json!("r");
        tell.push(reply);
    }
    if row["changeAnswer"].is_array() {
        tell.push(entry("changeAnswer", "Change my answer"));
    }
    let mut back = Vec::new();
    if has("markUnread") {
        back.push(entry("markUnread", "Mark as unread"));
    }
    if row["askLater"].is_array() {
        back.push(entry("askLater", "Ask again later"));
    }
    let mut elsewhere = Vec::new();
    if has("showInChat") {
        elsewhere.push(entry("showInChat", "Show in chat"));
    }
    if !text(row, "copyText").is_empty() {
        elsewhere.push(entry("copyText", "Copy"));
    }
    if !page.is_empty() {
        elsewhere.extend(page);
    } else if !text(row, "reference").is_empty() {
        elsewhere.push(entry("copyReference", "Copy reference"));
    }
    elsewhere.extend(for_agents(row));
    under_headings(
        answer,
        [
            ("Tell the agent", tell),
            ("Back in my Inbox", back),
            (super::page_menu::ELSEWHERE, elsewhere),
        ],
    )
}

fn under_headings(answer: Vec<Value>, sections: [(&str, Vec<Value>); 3]) -> Vec<Value> {
    let headed =
        !answer.is_empty() || sections.iter().filter(|(_, rows)| !rows.is_empty()).count() > 1;
    let own = sections
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .flat_map(|(label, rows)| {
            headed
                .then(|| json!({ "heading": true, "label": label }))
                .into_iter()
                .chain(rows)
        });
    answer.into_iter().chain(own).collect()
}
