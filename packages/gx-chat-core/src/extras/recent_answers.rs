//! The Needs you dock's Recent drawer: how long an answered ask stays, how many rows the drawer
//! shows before "See all answers" opens the history window, what kind of ask each row was (its
//! icon), and what its read-only view shows (`readOnly`): the details, the choices with the
//! reader's pick marked, and the words they typed. Every renderer reads these from the rows the
//! core builds (`work_cards::dock_with`), so the desktop, the web build and the phone agree.
//!
//! CDXC:Coordinators 2026-12-04 DECISION:
//! User, on the "Needs you: a better Recent drawer" page: Recent keeps answered items for 24 hours
//! (Q413, was one hour, at most 12), shows 5 rows then a way into a full history window (Q412 C),
//! gives each row the same kind icon as the open Needs you rows in green with a denied approval
//! staying red (Q414 B), and a click opens the same panel as an open ask, marked answered and
//! read only (pages open as themselves, locked; forms in the Resources modal). What its menu still
//! does since 2026-12-28 is in `recent_menu.rs`, with the user's words.
//!
//! CDXC:Coordinators 2026-12-08 DECISION:
//! User, dropping the "Marked 1 status seen · Undo" toast: "i want to be able to mark as unread
//! from "recent" for everything there to bring them back to their original area tho". A Recent row
//! that can come back carries `markUnread` (`markInboxUnread`): the computer's ⋯ and right-click
//! menu and the phone's long press show Mark as unread, which puts it back where it was, unread,
//! on every client through gxserver: a status under Statuses (a page un-seen and un-opened, a
//! to-do style status unseen), a to-do (answered, done or dismissed, which now also waits in
//! Recent) open again under Pings or Blocked. An answered question, form, work item ask or
//! approval has already reached the agent and a finished work item is done, so they carry none:
//! a question's other answers are Change my answer (`recent_menu.rs`).

use ghostex_gx_protocol::answer_with_note;
use serde_json::{json, Value};

/// How long an answered ask, to-do, page, form or approval stays in Recent.
pub const RECENT_KEPT_MS: i64 = 24 * 60 * 60 * 1000;

/// The rows the drawer shows before its "See all answers" row; the rest are in the history window.
pub const RECENT_SHOWN: usize = 5;

/// A guard against a runaway agent: Recent never carries more rows than this, newest first.
pub const RECENT_MAX: usize = 200;

/// A Recent row's short answer (`outcome`), drawn as a quiet preview between its title and its
/// time: the answer on one line (every run of spaces and line breaks one space), or "" for none
/// and for a generic "Answered", "Handled" or "Done" the green mark already says (Q4784 A). The
/// renderers cut it with an ellipsis at their width; the whole answer is in its read-only view.
///
/// CDXC:Coordinators 2026-12-06 DECISION:
/// User, of a Recent row whose typed reply showed in a tall box over three lines: "ugly AF, should
/// be only 1 line always". Every Inbox row is one line: the answer is a one-line muted preview
/// with no box or fill behind it, on the desktop, the web build and the phone.
pub fn outcome(answer: &str) -> String {
    let answer = answer.trim();
    if ["answered", "handled", "done"]
        .iter()
        .any(|word| answer.eq_ignore_ascii_case(word))
    {
        return String::new();
    }
    answer.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The read-only view of an answered question or to-do: its choices with the ones the reader
/// picked marked, and the words they typed instead of a pick (`said`). `answer` is the answer as
/// stored. A typed Reply is stored as the answer itself, so an answer that is not one of the
/// choices (or a comma-joined set of them, for a pick-several ask) reads as typed words. `note` is
/// what they wrote beside a pick, shown in the same place.
pub fn read_only(labels: &[String], answer: &str, note: &str) -> Value {
    let answer = answer.trim();
    let picked: Vec<&str> = if answer.is_empty() {
        Vec::new()
    } else if labels.iter().any(|label| label == answer) {
        vec![answer]
    } else {
        let parts: Vec<&str> = answer.split(", ").map(str::trim).collect();
        if !labels.is_empty() && parts.iter().all(|part| labels.iter().any(|l| l == part)) {
            parts
        } else {
            Vec::new()
        }
    };
    let generic = ["answered", "handled", "done"]
        .iter()
        .any(|word| answer.eq_ignore_ascii_case(word));
    let said = if picked.is_empty() && !generic {
        answer_with_note(answer, note)
    } else {
        note.to_string()
    };
    json!({
        "choices": labels
            .iter()
            .map(|label| json!({ "label": label, "picked": picked.contains(&label.as_str()) }))
            .collect::<Vec<_>>(),
        "said": said,
        "answer": answer_with_note(answer, note),
    })
}

/// The labels of a work item ask's `answers` (`[{label, recommended}]`) or a to-do's (`["Yes"]`).
pub fn labels_of(answers: &Value) -> Vec<String> {
    answers
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|answer| {
            answer
                .as_str()
                .or_else(|| answer["label"].as_str())
                .map(str::to_string)
        })
        .filter(|label| !label.is_empty())
        .collect()
}

/// Keeps the newest [`RECENT_MAX`] rows (newest first).
pub fn trim(rows: Vec<Value>) -> Vec<Value> {
    rows.into_iter().take(RECENT_MAX).collect()
}
