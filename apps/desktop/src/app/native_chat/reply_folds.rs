//! The Summary view's shut replies: an older reply of the agent as one "Agent reply" line that
//! opens onto the reply, in the reply's own place (gx-chat-core `transcript/reply_folds.rs` has the
//! user's words and which replies are shut).
//!
//! CDXC:SessionChat 2026-12-28 WHY:
//! Switching the view folds many replies at once, above and around what the reader is on, so it can not use `anchor_disclosure_toggle` (one key, one header). At the bottom the list follows its tail, and the rows down there keep their heights, so nothing moves. Anywhere else one row that does not fold is held where it stands: before each layout the rows above it are measured as this frame draws them and the list is scrolled to match, so the row never leaves its place, not even for the one frame a correction after painting (answer_anchor.rs) would show.
//!
//! CDXC:SessionChat 2026-12-28 SEE-ALSO:
//! apps/mobile/app/src/chat/native/transcript/replyFolds.tsx (the phone's lines).

use super::appearance::ChatAppearance;
use super::pagination::row_ids;
use super::state::NativeChatView;
use ghostex_gx_chat_core::TranscriptItem;
use ghostex_gx_chat_core::transcript::native_markdown::NATIVE_VISUAL_OPEN;
use ghostex_gx_chat_core::transcript::reply_folds::key as fold_key;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AvailableSpace, Context, IntoElement as _, ListOffset, ParentElement as _,
    Styled as _, Window, div, px, size,
};
use serde_json::Value;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Weak};

/// The space between a shut reply's line and the reply it opens onto.
const LINE_GAP: f32 = 4.0;

#[derive(Default)]
pub(super) struct ReplyFoldView {
    /// The snapshot's shut replies, read once per snapshot (as `is_final_reply` does).
    shut: std::cell::RefCell<Option<(Weak<Value>, Rc<HashSet<String>>)>>,
    /// The replies on screen that are folding or unfolding because the view changed, by fold key:
    /// their line comes and goes with the motion.
    switching: HashSet<String>,
    hold: Option<HeldRow>,
}

/// The row that stays where it is while replies above it fold.
#[derive(Clone)]
struct HeldRow {
    index: usize,
    ids: Vec<String>,
    /// Where on screen (window coordinates) its top stays.
    top: f32,
    /// The scroll position it was last placed at: another one means the reader scrolled.
    placed: Option<ListOffset>,
}

/// One reply's fold as this frame draws it.
struct ReplyFold {
    key: String,
    open: bool,
    /// It moves because the view changed, not because the reader pressed the line.
    switching: bool,
}

fn shut_ids(snapshot: &Value) -> HashSet<String> {
    snapshot["replyFolds"]["replies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|reply| reply.as_str().map(str::to_owned))
        .collect()
}

/// The row of the newest reply, from which on everything draws as in Normal; 0 outside Summary.
fn until(snapshot: &Value) -> usize {
    snapshot["replyFolds"]["until"].as_u64().unwrap_or(0) as usize
}

/// Whether a row draws a page's card, which Summary shows small before the newest reply.
fn draws_page(item: &TranscriptItem) -> bool {
    let holds = |row: &Value| {
        row["text"]
            .as_str()
            .is_some_and(|text| text.contains(NATIVE_VISUAL_OPEN))
    };
    match item {
        TranscriptItem::Message { message } => holds(message),
        TranscriptItem::CompletedWork {
            artifacts,
            final_message,
            ..
        } => artifacts.iter().chain(final_message).any(|row| holds(row)),
        TranscriptItem::GroupedWork { turns, .. } => turns.iter().any(|turn| {
            turn.artifacts
                .iter()
                .chain(&turn.final_message)
                .any(|row| holds(row))
        }),
        _ => false,
    }
}

impl NativeChatView {
    fn shut_replies(&self) -> Rc<HashSet<String>> {
        let current = Arc::as_ptr(&self.snapshot);
        let mut cache = self.reply_folds.shut.borrow_mut();
        if let Some((built_from, ids)) = cache.as_ref()
            && built_from.as_ptr() == current
        {
            return Rc::clone(ids);
        }
        let ids = Rc::new(shut_ids(&self.snapshot));
        *cache = Some((Arc::downgrade(&self.snapshot), Rc::clone(&ids)));
        ids
    }

    /// Whether page cards in row `index` of the main list draw small (`collapsePageCards`).
    pub(super) fn page_cards_small_at(&self, index: usize) -> bool {
        index < until(&self.snapshot)
    }

    fn reply_fold(&self, message: &Value) -> Option<ReplyFold> {
        if self.in_subagent || message["role"] != "assistant" {
            return None;
        }
        let id = message["id"].as_str()?;
        let shut = self.shut_replies().contains(id);
        if !shut && self.reply_folds.switching.is_empty() {
            return None;
        }
        let key = fold_key(id);
        let switching = self.reply_folds.switching.contains(&key);
        (shut || switching).then(|| ReplyFold {
            open: !shut || self.is_expanded(&key, false),
            key,
            switching,
        })
    }

    /// A message row; in the Summary view an older reply is its "Agent reply" line, and the reply
    /// under it while it is open.
    pub(super) fn message_row(
        &mut self,
        message: &Arc<Value>,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(fold) = self.reply_fold(message) else {
            return self.message_row_open(message, p, window, cx);
        };
        let shut = self
            .shut_replies()
            .contains(message["id"].as_str().unwrap_or_default());
        let frame = self.disclosure_frame(&fold.key, fold.open, cx);
        if frame.is_none() && fold.switching {
            self.reply_folds.switching.remove(&fold.key);
            if !shut {
                self.disclosure_motion.borrow_mut().forget_key(&fold.key);
                return self.message_row_open(message, p, window, cx);
            }
        }
        let line = self.disclosure(
            fold.key.clone(),
            "Agent reply".to_string(),
            fold.open,
            None,
            p,
            cx,
        );
        // Switching the view, the line takes its room as the reply gives its own up.
        let line = match frame.filter(|_| fold.switching) {
            Some(frame) => {
                let height = self
                    .disclosure_motion
                    .borrow_mut()
                    .height(&fold.key, "line");
                let mut coming = frame;
                coming.log = 1.0 - frame.log;
                coming.rows_opacity = coming.log;
                super::disclosure_motion::motion_clip(height, coming, 0.0, 0.0, line)
            }
            None => line,
        };
        let column = div().flex().flex_col().w_full().min_w_0().child(line);
        if !fold.open && frame.is_none() {
            return column.into_any_element();
        }
        let reply = self.message_row_open(message, p, window, cx);
        let body = div()
            .w_full()
            .min_w_0()
            .when(!fold.switching, |body| body.pt(px(LINE_GAP * p.scale)))
            .child(reply)
            .into_any_element();
        column
            .child(self.disclosure_body_motion(&fold.key, frame, 0.0, body))
            .into_any_element()
    }

    /// Once per batch of snapshots, `before` being the one drawn: the replies that folded or
    /// unfolded are measured again, and what the reader is on stays where it is.
    pub(super) fn sync_reply_folds(&mut self, before: &Value, cx: &gpui::App) {
        let snapshot = Arc::clone(&self.snapshot);
        if before["replyFolds"] == snapshot["replyFolds"] {
            return;
        }
        let (was, now) = (shut_ids(before), shut_ids(&snapshot));
        let view_changed = before["replyFolds"].is_null() != snapshot["replyFolds"].is_null();
        let (was_until, now_until) = (until(before), until(&snapshot));
        let count = self.list.item_count().min(self.items.len());
        // Rows whose page cards change size.
        let resized = was_until.min(now_until)..was_until.max(now_until);
        let folds = |item: &TranscriptItem| -> Vec<String> {
            row_ids(item)
                .into_iter()
                .filter(|id| was.contains(id) != now.contains(id))
                .collect()
        };
        let view = self.list.viewport_bounds();
        let visible: Vec<(usize, f32)> = (self.list.logical_scroll_top().item_ix..count)
            .map_while(|index| {
                let bounds = self.list.bounds_for_item(index)?;
                (bounds.top() < view.bottom()).then(|| (index, bounds.top().as_f32()))
            })
            .collect();
        let following = self.list.is_following_tail();
        if view_changed {
            for (index, _) in &visible {
                for id in folds(&self.items[*index]) {
                    let key = fold_key(&id);
                    // One the reader opened in Summary stays open, so only its line comes or goes.
                    if self.is_expanded(&key, false) || cx.reduce_motion() {
                        continue;
                    }
                    self.disclosure_motion
                        .borrow_mut()
                        .drawn_as(&key, !was.contains(&id));
                    self.reply_folds.switching.insert(key);
                }
            }
            if !following && !self.answer_hold_active() {
                let still = |index: usize| {
                    folds(&self.items[index]).is_empty()
                        && !(resized.contains(&index) && draws_page(&self.items[index]))
                };
                let from = was_until.max(now_until);
                // The newest reply and the running turn first; else the top row that does not
                // fold; else the line of the reply that fills the screen.
                let held = visible
                    .iter()
                    .find(|(index, _)| *index >= from && still(*index))
                    .or_else(|| visible.iter().find(|(index, _)| still(*index)))
                    .copied()
                    .or_else(|| {
                        visible
                            .first()
                            .map(|(index, top)| (*index, top.max(view.top().as_f32())))
                    });
                self.reply_folds.hold = held.map(|(index, top)| HeldRow {
                    index,
                    ids: row_ids(&self.items[index]),
                    top,
                    placed: None,
                });
            }
        } else if !following {
            // CDXC:SessionChat 2026-12-28 WHY: a reply stops being the newest when the next one
            // is done. A reader who scrolled up and has it on screen may be in the middle of it,
            // so it stays open under them and folds the next time the view is switched on.
            for (index, _) in &visible {
                for id in folds(&self.items[*index]) {
                    if now.contains(&id) {
                        self.expanded.insert(fold_key(&id));
                    }
                }
            }
        } else if !cx.reduce_motion() {
            for (index, _) in &visible {
                for id in folds(&self.items[*index]) {
                    let key = fold_key(&id);
                    self.disclosure_motion
                        .borrow_mut()
                        .drawn_as(&key, !was.contains(&id));
                    self.reply_folds.switching.insert(key);
                }
            }
        }
        let first = (0..resized.end.min(count))
            .find(|index| {
                resized.contains(index) && draws_page(&self.items[*index])
                    || !folds(&self.items[*index]).is_empty()
            })
            .unwrap_or(count);
        let end = resized.end.min(count);
        if first < end {
            self.list.remeasure_items(first..end);
        }
    }

    /// Paints nothing; placed before the transcript list, so the list lays out where the held row
    /// needs it.
    pub(super) fn reply_fold_hold(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.reply_folds.hold.as_ref()?;
        let chat = cx.entity();
        let after = chat.clone();
        Some(
            gpui::canvas(
                move |_, window, cx| place_held_row(&chat, window, cx),
                // The list has laid out: the motions go back to the running clock.
                move |_, _, _, cx| {
                    after.update(cx, |chat, _| {
                        chat.disclosure_motion.borrow_mut().hold_clock(None)
                    })
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    /// The held row's index and place, or `None` once the reader or another rule moved the list.
    fn held_reply_row(&mut self) -> Option<(usize, f32)> {
        let hold = self.reply_folds.hold.as_ref()?;
        let same = |index: usize| {
            self.items
                .get(index)
                .is_some_and(|item| row_ids(item).first() == hold.ids.first())
        };
        let index = Some(hold.index)
            .filter(|index| same(*index))
            .or_else(|| (0..self.items.len()).find(|index| same(*index)));
        let top = self.list.logical_scroll_top();
        let moved = hold.placed.is_some_and(|placed| {
            placed.item_ix != top.item_ix || placed.offset_in_item != top.offset_in_item
        });
        let held = index.map(|index| (index, hold.top));
        if held.is_none()
            || moved
            || self.list.is_following_tail()
            || self.list.is_scrollbar_dragging()
            || self.list.viewport_bounds().size.width <= px(0.0)
        {
            self.reply_folds.hold = None;
            return None;
        }
        held
    }
}

/// Scrolls the list so the held row's top is where it was, with the rows above it as tall as this
/// frame draws them.
fn place_held_row(chat: &gpui::Entity<NativeChatView>, window: &mut Window, cx: &mut gpui::App) {
    let Some((index, top)) = chat.update(cx, |chat, _| chat.held_reply_row()) else {
        return;
    };
    // The list draws the same rows again right after this, at the same moment of their motion.
    let list = chat.update(cx, |chat, _| {
        chat.disclosure_motion
            .borrow_mut()
            .hold_clock(Some(web_time::Instant::now()));
        chat.list.clone()
    });
    let view = list.viewport_bounds();
    let space = size(
        AvailableSpace::Definite(view.size.width),
        AvailableSpace::MinContent,
    );
    let mut at = index;
    let mut above = px(top) - view.top();
    while above > px(0.0) && at > 0 {
        at -= 1;
        let mut row = chat.update(cx, |chat, cx| chat.transcript_row(at, window, cx));
        above -= row.layout_as_root(space, window, cx).height;
    }
    let placed = ListOffset {
        item_ix: at,
        // The chat's own top, when there is not enough above the row to fill the space.
        offset_in_item: (-above).max(px(0.0)),
    };
    list.scroll_to(placed);
    chat.update(cx, |chat, _| {
        let moving = {
            let motions = chat.disclosure_motion.borrow();
            let mut switching = chat.reply_folds.switching.iter();
            switching.any(|key| motions.is_moving(key))
        };
        if let Some(hold) = chat.reply_folds.hold.as_mut() {
            // One more frame once nothing moves, for the settled heights.
            if moving || hold.placed.is_none() {
                hold.index = index;
                hold.placed = Some(placed);
                window.request_animation_frame();
            } else {
                chat.reply_folds.hold = None;
            }
        }
    });
}
