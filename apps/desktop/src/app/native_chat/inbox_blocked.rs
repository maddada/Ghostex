//! The Inbox header's "N blocked" chip (work_cards/header.rs `work_dock_header`): it opens the Inbox
//! itself, not the Work panel. With one blocked row it also opens that row, as a click on the row
//! does; with more it shows the Inbox at the first of them. The GPUI web build compiles this file
//! too.

use super::{state::NativeChatView, transcript::text};
use gpui::{Context, Window};
use serde_json::Value;

/// Whether a click on this Inbox row opens its target at once (a page, a form, a thread) instead
/// of the ask panel. Shared by the row's own click (work_cards/row.rs `dock_row_look`) and the blocked
/// chip, so both open the same thing.
pub(super) fn dock_row_opens_directly(row: &Value) -> bool {
    row["open"].is_object()
        && (row["page"] == true
            || matches!(text(row, "kind").as_str(), "form" | "thread" | "threadWait"))
}

impl NativeChatView {
    /// The bar's "to review" count: opens the Inbox with Review unfolded.
    pub(super) fn open_inbox_at_review(&mut self, cx: &mut Context<Self>) {
        self.show_inbox(cx);
        let folded = self.snapshot["workDock"]["statuses"]["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|section| section["id"] == "review" && section["folded"] == true);
        if folded && !self.effective_dock_section_open("statuses:review", false) {
            self.toggle_optimistic_dock_section("statuses:review", false, cx);
            self.invoke(
                serde_json::json!({ "type": "inboxStatuses", "op": "unfold", "section": "review" }),
                cx,
            );
        }
        self.notify_inbox(cx);
    }

    /// The blocked chip's click.
    ///
    /// CDXC:Coordinators 2026-12-07 DECISION:
    /// User, of the "1 blocked" chip in the Inbox bar: "when i click on blocked here open the inbox
    /// and then open what's blocked if ther'es just one ... don't open the full work items
    /// sidebar/columns view". The chip expands the Inbox (as its header does); with exactly one
    /// blocked row it opens that row as a click on it would, and with more it scrolls the Inbox to
    /// the first and highlights it (the Inbox's keyboard highlight, so the arrow keys go on from
    /// there). Supersedes the chip opening the Work panel at its Blocked group (Q4681); the needs
    /// you and in progress chips still do that.
    pub(super) fn open_inbox_at_blocked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = self.snapshot["workDock"].clone();
        self.show_inbox(cx);
        let rows: Vec<Value> = dock["rows"].as_array().cloned().unwrap_or_default();
        let limit = self.inbox_ping_limit();
        let blocked: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| text(row, "status") == "blocked" && row["settled"] != true)
            .map(|(index, _)| index)
            .collect();
        match blocked.as_slice() {
            [] => {}
            [only] => {
                let row = &rows[*only];
                if dock_row_opens_directly(row) && !row["notice"].is_object() {
                    self.open_work_target(row["open"].clone(), window, cx);
                } else {
                    self.open_dock_ask_modal(&text(row, "key"), window, cx);
                }
            }
            [first, ..] => {
                // A row past the first `limit` sits in the "Show N more" fold.
                if *first >= limit {
                    self.expanded
                        .insert(super::work_cards::DOCK_ALL_ROWS.to_string());
                }
                let handle = self
                    .board
                    .inbox_focus_handle
                    .get_or_insert_with(|| cx.focus_handle())
                    .clone();
                self.set_inbox_focus(*first);
                handle.focus(window, cx);
            }
        }
        cx.notify();
    }
}
