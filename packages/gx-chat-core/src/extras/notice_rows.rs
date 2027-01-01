//! A notice in the Inbox is one plain row that says what is asked; its card opens floating over the
//! app. Marks those rows (`notice: {title, open}`): the renderers draw `title` with no answers on
//! the row, and a press runs `open`, or opens the row's own panel when it is `null`.
//!
//! CDXC:Inbox 2026-12-26 DECISION:
//! User, of a secret request drawn as a whole card in the Inbox: "this kind of notice and ALL kinds
//! of notices should NEVER appear INSIDE the inbox / they should appear as a item in the inbox top
//! of pings / and if i click u show me this floating basically / please fix for all siilar cases".
//! Secret requests, approvals (this chat's and a thread's: a connector, a command, a file, a plan, a
//! folder), what only the user may allow (pairing), sign-ins, usage limits and held Collab messages
//! are plain rows, first in Pings. Every answer is on the floating card.
//! Later that day, shown the full Inbox's rows with one Answer button or with Deny and Allow, the
//! user picked the two buttons (Q3091): "would be good if all those rows had allow and deny etc
//! buttons aligned and 3 dots on the right most right". So a permission's row there also has Allow
//! and Deny (`inbox_catch_up/answers.rs` `with_roles`).
//! SEE-ALSO: `inbox_catch_up` (`open`, the card), apps/desktop/src/app/native_chat/work_cards/row.rs,
//! apps/desktop/src/app/native_inbox/rows.rs, apps/mobile/app/src/chat/native/cards/WorkCards.tsx.

use serde_json::{json, Value};

use crate::extras::relayed_approvals;
use crate::state::ChatState;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether `row` is a thread's wait whose card can be answered from here. An older computer sends
/// no card, so its row opens the thread.
pub(crate) fn is_thread_card(row: &Value) -> bool {
    text(row, "kind") == "threadWait" && !text(row, "card").is_empty()
}

/// Marks the dock rows that are notices. Collab's are marked where they are built (`dock_stack`).
pub(crate) fn mark(state: &ChatState, rows: &mut [Value]) {
    for row in rows {
        let title = match text(row, "kind") {
            _ if row["settled"] == true => continue,
            "approval" | crate::extras::owner_asks::KIND if row["step"]["folds"] == true => {
                let targets: Vec<&str> = (row["step"]["targets"].as_array().into_iter().flatten())
                    .map(|target| text(target, "fullText"))
                    .collect();
                format!("{} {}", text(row, "title"), targets.join(", "))
            }
            "secret" | crate::extras::owner_asks::KIND => text(row, "title").to_string(),
            "approval" => asked(text(row, "title"), text(row, "path"), text(row, "command")),
            "threadWait" if is_thread_card(row) => relayed_approvals::relayed_cards(state)
                .iter()
                .find(|card| text(card, "key") == text(row, "card"))
                .map(title_of)
                .unwrap_or_else(|| text(row, "title").to_string()),
            _ => continue,
        };
        row["notice"] = json!({
            "title": one_line(&title),
            "open": { "type": "inboxCatchUp", "op": "open", "key": row["key"] },
        });
    }
}

/// What a thread's card asks, in a few words.
pub(crate) fn title_of(card: &Value) -> String {
    // A limit in the words of its card, which say whose it is. Every thread at the same limit has the
    // same ones, so the row says which thread too.
    if text(card, "kind") == "account" {
        let title = relayed_approvals::account_title(card);
        let thread = text(card, "title").trim();
        return match thread {
            "" => title,
            thread => format!("{title}: {thread}"),
        };
    }
    // Its computer names it, unless that is one from before 2026-12-26.
    let short = relayed_approvals::short_title(card);
    if !short.is_empty() {
        return short;
    }
    if let Some(line) = crate::questions::plain_step::of_card(card)
        .as_ref()
        .and_then(crate::questions::plain_step::line)
    {
        return line;
    }
    let (_, title, _, code, code_label, _) = relayed_approvals::body(card);
    match text(card, "kind") {
        "connector" if code_label == "Command" => asked(&title, "", &code),
        "connector" => connector(&title),
        "trust" | "signIn" | "dialog" | "screen" => title,
        _ => asked(&title, &relayed_approvals::approval_path(card), &code),
    }
}

/// "Edit: src/main.rs", "Run: git push", "Approve plan and start implementing", or the agent's own
/// words. `title` is the card's (`questions::notice_tone`): it tells a command from another tool.
fn asked(title: &str, path: &str, code: &str) -> String {
    let words = match path {
        "" => code.lines().map(str::trim).find(|line| !line.is_empty()),
        path => Some(path),
    };
    let Some(words) = words else {
        return title.to_string();
    };
    let says = |wants: &str| title.contains(wants);
    if says("wants to edit a file") {
        format!("Edit: {words}")
    } else if says("wants to read files") {
        format!("Read: {words}")
    } else if says("wants to use a tool") || says("wants to reach the web") {
        words.to_string()
    } else if path.is_empty() {
        format!("Run: {words}")
    } else {
        format!("Edit: {words}")
    }
}

/// "Allow this agent to run create_frame in doop through Executor?" (server/src/connectors/agent/calls.rs
/// `card_question`) as "Doop: create frame"; any other words as they are.
fn connector(question: &str) -> String {
    let Some(rest) = question.strip_prefix("Allow this agent to run ") else {
        return question.to_string();
    };
    let rest = rest.split_once("? ").map_or(rest, |(first, _)| first);
    let Some((labels, provider)) = rest.trim_end_matches('?').rsplit_once(" through ") else {
        return question.to_string();
    };
    let tools: Vec<(&str, &str)> = labels
        .split(", ")
        .filter_map(|label| label.rsplit_once(" in "))
        .collect();
    let app = match tools.first() {
        Some((_, app)) if tools.iter().all(|(_, other)| other == app) => *app,
        _ => return format!("{provider}: {labels}"),
    };
    // A label that names no app belongs to none of them.
    if tools.len() != labels.split(", ").count() {
        return format!("{provider}: {labels}");
    }
    let names: Vec<String> = tools
        .iter()
        .map(|(tool, _)| tool.replace('_', " "))
        .collect();
    // Two apps of one name are told apart by an id (server/src/connectors/executor/agent.rs), which
    // the card keeps.
    let app = app.split_once(" (app ").map_or(app, |(name, _)| name);
    let mut letters = app.chars();
    let app = letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect::<String>())
        .unwrap_or_default();
    format!("{app}: {}", names.join(", "))
}

/// One line with its hidden characters marked, as every text an agent wrote on an approval.
fn one_line(words: &str) -> String {
    crate::questions::approval_text::plain_visible(words)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
