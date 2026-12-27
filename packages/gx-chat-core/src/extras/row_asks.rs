//! What an Inbox row asks for, in the one quiet word it shows while nothing points at it.
//!
//! CDXC:Inbox 2026-12-27 DECISION:
//! User, of the full Inbox: "here we're showing too many things while not hovered over the item pls fix", then picked "The quiet word says what it asks" ("just hide") for the rows and "All of them hide" for the section headers. A row at rest is its icon, its title and one word at the right: what it asks, or its time when it asks nothing. Pointed at, or reached with the keyboard, its buttons and ⋯ take that place, and nothing grows. A header's buttons show the same way. Supersedes the 2026-11-24 rule that answer buttons are always visible on a row, the 2026-12-26 one that a suggestion's Queue it and Dismiss show without hovering, the line under an In progress row (now in its tooltip), and the always visible clock of earlier the same day.
//! SEE-ALSO: apps/desktop/src/app/native_inbox/rows.rs and native_chat/work_cards/row.rs.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asks {
    Allow,
    Secret,
    Choices(usize),
    ToDo,
    Answer,
    Check,
}

/// What `row` asks: a row above the chat box or an item of the Inbox of every project. `None` for
/// one that asks nothing, which shows its time.
pub fn asks(row: &Value) -> Option<Asks> {
    let kind = row["kind"].as_str().unwrap_or_default();
    if row["review"].is_object() {
        return Some(Asks::Check);
    }
    let quiet = row["finished"] == true
        || row["settled"] == true
        || row["note"] == true
        || row["unsnooze"].is_object()
        || matches!(kind, "suggestion" | "savedAnswer" | "finished");
    if quiet {
        return None;
    }
    if kind == "approval" || row["waitKind"] == "approval" {
        return Some(Asks::Allow);
    }
    if kind == "secret" || row["waitKind"] == "secret" {
        return Some(Asks::Secret);
    }
    let answers = (row["answers"].as_array())
        .or_else(|| row["buttons"].as_array())
        .map_or(&[][..], Vec::as_slice);
    match answers {
        [only] if only["label"] == "Done" => Some(Asks::ToDo),
        [_, _, ..] => Some(Asks::Choices(answers.len())),
        [_] => Some(Asks::Answer),
        // A thread that waits, a blocked item and a page taken back have nothing to answer here.
        [] if matches!(kind, "threadWait" | "blocked" | "item" | "withdrawnPage") => None,
        [] => Some(Asks::Answer),
    }
}
