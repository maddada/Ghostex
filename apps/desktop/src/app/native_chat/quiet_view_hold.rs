//! A Quiet View line that shuts by itself because the agent stopped, kept open under a reader who
//! is in the middle of it (gx-chat-core `quiet_view::last_stays_open` has the user's words).
//!
//! CDXC:SessionChat 2026-12-28 WHY:
//! The line folds the rows it holds, so a reader who scrolled up into a long one would lose what they are reading, and the shorter list would jump to its end. At the end of the chat the list follows its tail and the fold slides the chat down with its end in place. So a line on screen away from the end stays open until the list follows its tail again, by a scroll, the down button or a message sent, and folds then.

use super::state::NativeChatView;
use serde_json::Value;
use std::collections::HashSet;

/// The lines the core shows open in `snapshot`, by key.
fn open_lines(snapshot: &Value) -> impl Iterator<Item = &Value> {
    snapshot["quietView"]["stretches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|line| line["open"] == true)
}

impl NativeChatView {
    /// Called when new snapshots were applied, before the rows are remeasured: holds the lines
    /// that were open in `before` by default, no longer are, and are on screen away from the end.
    pub(super) fn hold_read_quiet_lines(&mut self, before: &Value) {
        let snapshot = std::sync::Arc::clone(&self.snapshot);
        if before["quietView"] == snapshot["quietView"] {
            return;
        }
        let open: HashSet<&str> = open_lines(&snapshot)
            .filter_map(|line| line["key"].as_str())
            .collect();
        // Open by itself again (the agent works on): the next stop decides anew.
        self.held_quiet_lines
            .retain(|key| !open.contains(key.as_str()));
        let shut: Vec<&str> = open_lines(before)
            .filter_map(|line| line["key"].as_str())
            .filter(|key| {
                !open.contains(key)
                    && !self.expanded.contains(*key)
                    && !self.collapsed.contains(*key)
            })
            .collect();
        if shut.is_empty() {
            return;
        }
        // A reader a few pixels short of the end is at the end.
        self.follow_tail_if_near_end();
        if self.list.is_following_tail() {
            return;
        }
        for key in shut {
            let on_screen = self.quiet_stretch_span(key).is_some_and(|mut rows| {
                let view = self.list.viewport_bounds();
                rows.any(|row| {
                    self.list
                        .bounds_for_item(row)
                        .is_some_and(|row| row.bottom() > view.top() && row.top() < view.bottom())
                })
            });
            if on_screen {
                self.held_quiet_lines.insert(key.to_string());
            }
        }
    }

    /// Lets the held lines fold once the list follows its tail again. Runs as the transcript is
    /// drawn, before its list is laid out.
    pub(super) fn release_read_quiet_lines(&mut self) {
        if self.held_quiet_lines.is_empty() || !self.list.is_following_tail() {
            return;
        }
        for key in std::mem::take(&mut self.held_quiet_lines) {
            if let Some(rows) = self.quiet_stretch_span(&key) {
                self.list.remeasure_items(rows);
            }
        }
    }
}
