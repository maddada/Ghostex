//! One session's part of the Inbox of every project: its pings, finished items and snoozed ones as
//! short rows a list can draw without the chat (gxserver builds them, server/src/inbox_list).
//!
//! They are read from the same dock rows the chat's own Inbox and Catch up draw, so the list, the
//! counts and the chat never disagree; a row's commands are the chat's own, run for it by gxserver
//! (`crate::headless`).
//!
//! CDXC:Inbox 2026-12-23 DECISION:
//! User: "I want to have ability to catch up on a bunch of projects at once from the sidebar (button
//! there to open inbox view which brings everything from all the projects)". On the options page
//! they picked a sidebar row under New session, one project at a time, mute a project, remembered
//! projects and a count of pings only; how the list looks was left open and is grouped by project,
//! as recommended there. Supersedes Q65 "no list across sessions for now"
//! (server/src/session_needs_you/mod.rs).
//! SEE-ALSO: server/src/inbox_list/mod.rs (reads every session), packages/gx-core/src/inbox_list.rs
//! (joins the computers and groups by project), apps/desktop/src/app/native_inbox/ and
//! apps/mobile/app/src/inbox/ (the views).

use serde_json::{json, Value};

use crate::questions::model::{InteractivePrompt, TerminalNotice};
use crate::state::{ChatContext, ChatState};

use super::{answers, ask_rows, caught_up_statuses, note_status_id, status_id, text, why};

/// The most of an approval's command or an item's details a row carries.
const MAX_CHARS: usize = 4_000;

fn cut(words: &str) -> String {
    let words = words.trim();
    if words.chars().count() <= MAX_CHARS {
        return words.to_string();
    }
    let mut out: String = words.chars().take(MAX_CHARS).collect();
    out.push('\u{2026}');
    out
}

fn page_of(row: &Value) -> Value {
    let page = &row["open"]["page"];
    if page["url"].as_str().is_some_and(|url| !url.is_empty()) {
        json!({ "url": page["url"], "title": row["title"], "pageId": page["pageId"] })
    } else {
        Value::Null
    }
}

fn ping(state: &ChatState, context: &ChatContext, row: &Value) -> Value {
    let found = answers::of(state, context, row);
    let approval = &found.approval;
    let page = page_of(row);
    let only_done = found
        .list
        .as_array()
        .is_some_and(|list| matches!(list.as_slice(), [only] if text(only, "label") == "Done"));
    let is_approval = approval.is_object()
        || text(row, "kind") == "approval"
        || text(row, "waitKind") == "approval";
    let kind = if is_approval {
        "approval"
    } else if page.is_object() {
        "page"
    } else if only_done {
        "todo"
    } else if text(row, "kind") == "blocked" {
        "blocked"
    } else if text(row, "kind") == "threadWait" {
        "wait"
    } else {
        "question"
    };
    // An approval is never shown without what it allows, nor cut without saying so.
    let allows = |value: &Value, code: &str, display: &str, cut_field: &str| {
        let shown = &value[display];
        let words = if shown["hasHidden"] == true {
            text(shown, "fullText")
        } else {
            text(value, code)
        };
        let path = text(value, "path");
        json!({
            "code": cut(if words.trim().is_empty() { path } else { words }),
            "path": if words.trim().is_empty() { "" } else { path },
            "more": text(value, cut_field),
            "why": text(&value[if display == "codeDisplay" { "reason" } else { "note" }], "text"),
        })
    };
    let allows = if approval.is_object() {
        allows(approval, "code", "codeDisplay", "codeCut")
    } else if is_approval {
        allows(row, "command", "commandDisplay", "commandCut")
    } else {
        Value::Null
    };
    json!({
        "id": text(row, "key"),
        "kind": kind,
        "finished": false,
        "title": if approval.is_object() { approval["title"].clone() } else { row["title"].clone() },
        "from": why::from(state, row, text(approval, "threadTitle"), if only_done { why::Item::ToDo } else { why::Item::Ask }),
        "at": row["since"],
        "unread": row["unread"] == true,
        "reminder": row["reminder"] == true,
        "detail": if is_approval { String::new() } else { cut(text(row, "preview")) },
        "allows": allows,
        "busy": row["busy"] == true || approval["busy"] == true,
        "page": page,
        "answers": found.list,
        "multiple": row["multiple"] == true,
    })
}

/// A question card the agent is waiting on, which takes the chat box's place and so is no row of
/// the dock: it is answered in its chat.
fn question_card(state: &ChatState) -> Option<Value> {
    let Some(prompt) = InteractivePrompt::parse(state.session.prompt.as_ref()) else {
        // Claude's own menu after a safety check, in a terminal chat.
        return TerminalNotice::parse(state.session.terminal_notice.as_ref())
            .filter(|notice| notice.kind == "sessionPausedPrompt")
            .map(|notice| card(&notice.kind, &notice.title));
    };
    let first = prompt.questions().first()?;
    let title = match first.question.trim() {
        // A safety check's card says what happened in its title.
        _ if crate::questions::model_switch::is_model_switch(prompt.tool_use_id()) => {
            first.header.as_deref().unwrap_or("Question")
        }
        "" => first.header.as_deref().unwrap_or("Question"),
        question => question,
    };
    Some(card(prompt.tool_use_id().unwrap_or(title), title))
}

fn card(id: &str, title: &str) -> Value {
    json!({
        "id": format!("question-card:{id}"),
        "kind": "card",
        "finished": false,
        "title": title,
        "from": "Question",
        "at": Value::Null,
        "unread": true,
        "reminder": false,
        "detail": "",
        "allows": Value::Null,
        "busy": false,
        "page": Value::Null,
        "answers": Value::Null,
        "multiple": false,
    })
}

fn finished(state: &ChatState, row: &Value) -> Value {
    let id = status_id(row);
    let note = note_status_id(id).is_some();
    let review = &row["review"];
    let mut out = json!({
        "id": id,
        "kind": if note { "note" } else { "report" },
        "finished": true,
        "title": row["title"],
        "from": why::from(state, row, "", why::Item::Finished),
        "at": row["at"],
        "unread": true,
        "page": page_of(row),
        "read": row["seen"],
    });
    // For review: listed under its own heading by a client that knows it (`inbox_review`); an older
    // one shows it among the finished, with its plain Seen.
    if review.is_object() {
        out["review"] = json!({
            "pill": review["pill"],
            "icon": review["icon"],
            "what": review["what"],
            "opened": review["opened"],
            "link": row["statusAction"]["url"],
            "onOpen": review["onOpen"],
            "approve": review["approve"],
        });
    }
    out
}

/// `{pings, finished, snoozed}` of this chat, or `None` when it has none of them.
pub fn items(state: &ChatState, context: &ChatContext) -> Option<Value> {
    let dock = super::super::work_cards::dock(state, context);
    let rows = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let dock_rows = rows(&dock["rows"]);
    let pings: Vec<Value> = question_card(state)
        .into_iter()
        .chain(
            ask_rows(&dock_rows)
                .into_iter()
                .map(|row| ping(state, context, row)),
        )
        .collect();
    let done: Vec<Value> = caught_up_statuses(&rows(&dock["statuses"]["rows"]))
        .iter()
        .map(|row| finished(state, row))
        .collect();
    let snoozed: Vec<Value> = rows(&dock["snoozed"])
        .iter()
        .map(|row| {
            json!({
                "id": text(row, "key"),
                "title": row["title"],
                // "back in 40m", as the chat's Snoozed drawer says it.
                "back": row["age"],
                "unsnooze": row["unsnooze"],
            })
        })
        .collect();
    if pings.is_empty() && done.is_empty() && snoozed.is_empty() {
        return None;
    }
    Some(json!({ "pings": pings, "finished": done, "snoozed": snoozed }))
}
