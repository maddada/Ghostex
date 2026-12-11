//! The text only an open row shows: a tool's arguments and result, a file card's diff.
//!
//! CDXC:SessionChat 2026-09-21 DECISION: User chose to stop sending text a collapsed row never shows. A row asks for its detail while it is drawn open (or, with File edit previews on, while a file card is on screen), and the host sends only those (`rowDetails` in gx-chat-core).

use super::state::NativeChatView;
use gpui::{AnyElement, Context, IntoElement as _, ListState, Styled as _};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// One row of a transcript list: the session's own (`main`) or the subagent viewer's, with the
/// list's length when it was drawn, since a splice that changes the length moves the rows after it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RowRef {
    pub(super) main: bool,
    pub(super) index: usize,
    pub(super) count: usize,
}

/// Which transcript row asked for each detail, and the rows drawn since the last sync.
#[derive(Default)]
pub(crate) struct DetailRows {
    drawing: Option<RowRef>,
    owners: HashMap<String, RowRef>,
    drawn_main: HashSet<usize>,
    drawn_subagent: HashSet<usize>,
}

impl DetailRows {
    /// A transcript row is being drawn: what it asks for until [`Self::end_row`] is its own.
    pub(super) fn start_row(&mut self, main: bool, index: usize, count: usize) {
        self.drawing = Some(RowRef { main, index, count });
        if main {
            self.drawn_main.insert(index);
        } else {
            self.drawn_subagent.insert(index);
        }
    }

    pub(super) fn end_row(&mut self) {
        self.drawing = None;
    }

    pub(super) fn current_row(&self) -> Option<RowRef> {
        self.drawing
    }

    fn drawn(&self, main: bool) -> &HashSet<usize> {
        if main {
            &self.drawn_main
        } else {
            &self.drawn_subagent
        }
    }

    /// Remeasures only the rows whose detail keys changed when every changed key has a valid known
    /// owner on the current list lengths; otherwise falls back to remeasuring the affected list(s).
    pub(super) fn remeasure_changed_details(
        &self,
        before: &Value,
        after: &Value,
        main_list: &ListState,
        subagent_list: &ListState,
        subagent_open: bool,
    ) {
        if before == after {
            return;
        }
        let before_map = before.as_object();
        let after_map = after.as_object();
        let mut main_rows = Vec::new();
        let mut subagent_rows = Vec::new();
        let mut fallback_main = false;
        let mut fallback_subagent = false;
        let main_count = main_list.item_count();
        let subagent_count = subagent_list.item_count();
        let mut note_key = |key: &str| {
            match self.owners.get(key) {
                Some(row) if row.main && row.count == main_count && row.index < main_count => {
                    main_rows.push(row.index);
                }
                Some(row)
                    if !row.main
                        && row.count == subagent_count
                        && row.index < subagent_count =>
                {
                    subagent_rows.push(row.index);
                }
                Some(row) if row.main => fallback_main = true,
                Some(_) => fallback_subagent = true,
                None => {
                    fallback_main = true;
                    if subagent_open {
                        fallback_subagent = true;
                    }
                }
            }
        };
        if let Some(after_map) = after_map {
            for (key, value) in after_map {
                if before_map.and_then(|map| map.get(key)) != Some(value) {
                    note_key(key);
                }
            }
        }
        if let Some(before_map) = before_map {
            for key in before_map.keys() {
                if after_map.is_none_or(|map| !map.contains_key(key)) {
                    note_key(key);
                }
            }
        }
        if fallback_main {
            main_list.remeasure();
        } else {
            main_rows.sort_unstable();
            main_rows.dedup();
            for row in main_rows {
                main_list.remeasure_items(row..row + 1);
            }
        }
        if subagent_open {
            if fallback_subagent {
                subagent_list.remeasure();
            } else {
                subagent_rows.sort_unstable();
                subagent_rows.dedup();
                for row in subagent_rows {
                    subagent_list.remeasure_items(row..row + 1);
                }
            }
        }
    }
}

impl NativeChatView {
    /// Ask for a row's detail for as long as the row keeps being drawn needing it; `Null` until it arrives.
    pub(super) fn row_detail(
        &mut self,
        key: &str,
        kind: &str,
        message_id: &str,
        index: u64,
    ) -> Value {
        let mut rows = self.detail_rows.borrow_mut();
        if let Some(row) = rows.drawing {
            rows.owners.insert(key.to_string(), row);
        }
        self.detail_demand.insert(
            key.to_string(),
            json!({"key":key,"kind":kind,"messageId":message_id,"index":index}),
        );
        self.row_details[key].clone()
    }

    /// Whether `list`'s last layout drew every row it holds, so what those rows asked for is all they want.
    fn drew_every_held_row(list: &ListState, drawn: &HashSet<usize>) -> bool {
        let count = list.item_count();
        let held = list.last_measured_range();
        (held.start.min(count)..held.end.min(count)).all(|index| drawn.contains(&index))
    }

    /// Whether a detail sent earlier and not asked for since is no longer wanted: its row was drawn
    /// and did not ask (it closed), or every row the lists hold was drawn and none asked (it left).
    fn detail_released(&self, key: &str, rows: &DetailRows, every_held_row_drawn: bool) -> bool {
        if every_held_row_drawn {
            return true;
        }
        rows.owners.get(key).is_some_and(|row| {
            let list = if row.main {
                &self.list
            } else {
                &self.subagent_list
            };
            row.count == list.item_count() && rows.drawn(row.main).contains(&row.index)
        })
    }

    /// Paints nothing; placed after a transcript list so its prepaint runs after this frame's rows
    /// have been drawn, and defers the `rowDetails` sync without waking an extra display frame.
    ///
    /// CDXC:SessionChat 2026-10-01 WHY:
    /// Not being drawn is not the same as closing. gpui's list keeps the rows in its overdraw (the band just above and below the viewport) at the size they were last drawn and draws them again only once they are remeasured, so an open row there asked for its detail on the frame after a remeasure and was silent on the next. Taking that silence for "closed" dropped the detail, the host's reply remeasured the list, the row was drawn again without it and asked again: its height flipped on every sync, the transcript's height with it, and the scrollbar thumb jumped between two sizes and places for as long as the row sat just off screen. So a detail goes only when its own row is drawn without asking, or on a frame that drew every row the list holds (the one after any remeasure), which is when a row that scrolled away lets go.
    pub(super) fn row_detail_sync(&self, cx: &Context<Self>) -> AnyElement {
        let chat = cx.weak_entity();
        gpui::canvas(
            move |_, _, cx| {
                let Some(entity) = chat.upgrade() else {
                    return;
                };
                let should_sync = {
                    let chat = entity.read(cx);
                    if chat.detail_demand.is_empty() && chat.detail_sent.is_empty() {
                        let mut rows = chat.detail_rows.borrow_mut();
                        rows.drawn_main.clear();
                        rows.drawn_subagent.clear();
                        false
                    } else {
                        !chat.detail_sync_scheduled
                    }
                };
                if !should_sync {
                    return;
                }
                let _ = chat.update(cx, |chat, _| {
                    chat.detail_sync_scheduled = true;
                });
                let chat_ref = chat.clone();
                cx.defer(move |cx| {
                    let _ = chat_ref.update(cx, |chat, cx| {
                        chat.flush_row_detail_sync(cx);
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    fn flush_row_detail_sync(&mut self, cx: &mut Context<Self>) {
        self.detail_sync_scheduled = false;
        let mut demand = std::mem::take(&mut self.detail_demand);
        let mut rows = std::mem::take(&mut *self.detail_rows.borrow_mut());
        if demand.is_empty() && self.detail_sent.is_empty() {
            return;
        }
        let every_held_row_drawn = Self::drew_every_held_row(&self.list, &rows.drawn_main)
            && (!self.snapshot["subagent"].is_object()
                || Self::drew_every_held_row(&self.subagent_list, &rows.drawn_subagent));
        for (key, row) in &self.detail_sent {
            if !demand.contains_key(key) && !self.detail_released(key, &rows, every_held_row_drawn)
            {
                demand.insert(key.clone(), row.clone());
            }
        }
        rows.owners.retain(|key, _| demand.contains_key(key));
        *self.detail_rows.borrow_mut() = DetailRows {
            owners: rows.owners,
            ..DetailRows::default()
        };
        if demand == self.detail_sent {
            return;
        }
        let open: Vec<Value> = demand.values().cloned().collect();
        self.detail_sent = demand;
        self.invoke(json!({"type":"rowDetails","open":open}), cx);
    }
}
