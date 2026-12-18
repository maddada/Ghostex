//! The Inbox's fold once you have worked through it: it stays as you left it. A fold you made
//! (`hideWorkDock`) holds until something new opens the Inbox again; from then on that fold is
//! forgotten, so handling the new items leaves the Inbox open instead of folding it again.
//!
//! CDXC:Coordinators 2026-12-18 DECISION: User, "the inbox area closes currently by itself when i
//! finish going through the items there", picked Q1940 A "Stays as you left it": only the reader
//! folds the Inbox. Before this the fold remembered the pings there when it was made, and once no
//! ping was left that check ("nothing new since the fold") came out true on an empty list, so an
//! Inbox new pings had opened folded itself again as soon as the last one was handled, even with
//! Finished statuses still in it. Desktop, web and phone read the same `hidden`.

use crate::document::Document;
use crate::state::ChatState;

/// After a document is built: an Inbox the reader had folded that now shows its rows (something
/// new arrived) forgets that fold. The document itself does not change.
pub fn forget_reopened_fold(state: &mut ChatState, document: &Document) {
    if state.extras.panels.work_dock_hidden.is_none() {
        return;
    }
    let ghostex_gx_protocol::Tri::Value(dock) = &document.work_dock else {
        return;
    };
    let reopened =
        dock["hidden"] == false && dock["rows"].as_array().is_some_and(|rows| !rows.is_empty());
    if reopened {
        state.extras.panels.work_dock_hidden = None;
    }
}

/// The line an open Inbox shows where its pings were once no ping and no Finished status is left:
/// `{label}`, or `null` while something is. Recent, Snoozed and In progress stay under it.
///
/// CDXC:Coordinators 2026-12-18 DECISION: User picked Q1941 A "An All caught up line": one quiet
/// line where the pings were, with Recent under it, so a finished Inbox reads as done rather than
/// broken. Desktop, web and phone draw it.
pub fn caught_up(rows: &[serde_json::Value], statuses: &[serde_json::Value]) -> serde_json::Value {
    if rows.is_empty() && statuses.is_empty() {
        serde_json::json!({ "label": "All caught up" })
    } else {
        serde_json::Value::Null
    }
}
