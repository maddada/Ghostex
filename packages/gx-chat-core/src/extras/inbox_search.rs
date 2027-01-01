//! Search in the Inbox: while it is open the document also carries what this Inbox had before
//! Recent's day, so a title typed into the search finds it (`inboxPast`, and `older` in the dock).
//!
//! CDXC:Inbox 2026-12-30 DECISION:
//! User: "i want a button here to be able to search all my inbox please", "preferably i can search here in my already answered live pages too", "just need to search title nothing inside for now by quickly typing". The search looks through titles only: every section of the Inbox, then what was answered, seen or dismissed, however long ago. The old forms and Live pages are the Resources list's own rows (`questions::open_questions`), so nothing is stored or asked for a second time, and a gxserver that keeps fewer of them just finds fewer.
//!
//! None of it is built, kept or sent before the search is opened, and a renderer matches the titles
//! itself, so no letter waits for the core.
//! SEE-ALSO: apps/desktop/src/app/native_chat/inbox_search.rs (the field and the results).

use serde_json::{json, Value};
use std::sync::Arc;

use crate::document::SharedValue;
use crate::questions::open_questions::{
    over_because, page_url, QuestionListSection, READ_ONLY_QUERY, SEEN_STATUS,
};
use crate::state::{ChatContext, ChatState};

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// How far back what was answered is read: Recent's day, or everything there is while the search
/// is open.
pub fn kept_ms(state: &ChatState) -> i64 {
    if state.extras.panels.inbox_search {
        i64::MAX
    } else {
        super::recent_answers::RECENT_KEPT_MS
    }
}

/// `rows` as (Recent's, what is older than its day).
pub fn split_older(rows: Vec<(i64, Value)>, now_ms: i64) -> (Vec<(i64, Value)>, Vec<(i64, Value)>) {
    rows.into_iter()
        .partition(|(at, _)| now_ms - at <= super::recent_answers::RECENT_KEPT_MS)
}

/// The rows the last document carried, and the list they were read from.
pub type KeptPast = (Arc<Vec<QuestionListSection>>, SharedValue);

/// Every form and Live page of this chat with where it stands (`word`), newest first, `None` while
/// the search is shut. What still waits stands here too, as in Resources; a renderer leaves out
/// what the Inbox lists.
pub fn past_kept(
    state: &ChatState,
    context: &ChatContext,
    list: Option<&Arc<Vec<QuestionListSection>>>,
    kept: &mut Option<KeptPast>,
) -> Option<SharedValue> {
    let Some(list) = list.filter(|_| state.extras.panels.inbox_search) else {
        *kept = None;
        return None;
    };
    if let Some((from, value)) = kept {
        if Arc::ptr_eq(from, list) {
            return Some(value.clone());
        }
    }
    let value = SharedValue::from(past(state, context, list));
    *kept = Some((Arc::clone(list), value.clone()));
    Some(value)
}

fn past(state: &ChatState, context: &ChatContext, list: &[QuestionListSection]) -> Value {
    let now_ms = context.now_millis();
    let index = state.session.resource_index.view();
    let mut rows: Vec<(i64, Value)> = list
        .iter()
        .flat_map(|section| &section.rows)
        .filter(|row| matches!(row.kind.as_str(), "form" | "page"))
        .filter_map(|row| {
            let page = row.kind == "page";
            let entry = index.page_by_id_ignore_ascii_case(&row.id).filter(|_| page);
            let word = match row.status.as_str() {
                "answered" => "Answered",
                SEEN_STATUS | "opened" => "Seen",
                "canceled" => "Discarded",
                "later" => crate::questions::later::SNOOZED,
                "waiting" => "Not answered",
                // One its agent replaced by a newer version would only stand beside that one.
                "withdrawn"
                    if over_because(state, &row.id).is_some()
                        || entry.is_some_and(|entry| entry.withdrawn_by_user) =>
                {
                    "Withdrawn"
                }
                "withdrawn" => return None,
                _ => "",
            };
            let at = crate::questions::later::page_settled_at(state, &row.id, now_ms)
                .or(row.at_ms)
                .unwrap_or_default();
            // The index has the address of every page; one it does not know is a loaded reply's.
            let url = match entry.and_then(|entry| entry.url.as_deref().map(|url| (entry, url))) {
                Some((entry, url)) if entry.thread.is_some() => {
                    let joint = if url.contains('?') { '&' } else { '?' };
                    Some(format!("{url}{joint}{READ_ONLY_QUERY}"))
                }
                Some((_, url)) => Some(url.to_string()),
                None if page => page_url(state, &row.id),
                None => None,
            };
            let mut open = json!({ "type": "openResource", "id": row.id });
            if let Some(url) = url {
                open["page"] = json!({ "url": url, "title": row.title, "pageId": row.id });
            }
            Some((
                at,
                json!({
                    "key": format!("past:{}", row.id),
                    "kind": "answered",
                    "askKind": row.kind,
                    "title": row.title,
                    "word": word,
                    "at": at,
                    "open": open,
                }),
            ))
        })
        .collect();
    rows.sort_by(|left, right| right.0.cmp(&left.0));
    Value::Array(rows.into_iter().map(|(_, row)| row).collect())
}

/// The quiet word a row of Recent, or an older one, carries in the results.
pub fn word_of(row: &Value) -> &str {
    if let Some(word) = row["word"].as_str() {
        return word;
    }
    let settled = text(row, "settledWord");
    if !settled.is_empty() {
        return settled;
    }
    match text(row, "kind") {
        "finished" => return "Done",
        "withdrawnPage" => return "Withdrawn",
        _ => {}
    }
    let key = text(row, "key");
    if key.starts_with("dismissed:") {
        return "Discarded";
    }
    if key.starts_with("answered:status:") {
        return "Seen";
    }
    match (text(row, "askKind"), text(row, "status")) {
        ("approval", "denied") => "Denied",
        ("approval", _) => "Allowed",
        _ => "Answered",
    }
}
