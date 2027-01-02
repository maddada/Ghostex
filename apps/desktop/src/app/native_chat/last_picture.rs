//! What a chat last showed, kept after its view is gone, and what a chat that opens shows until it
//! has read its contents.
//!
//! CDXC:SessionChat 2026-12-28 WHY:
//! User, of the pinned coordinators: "when I click here in the sidebar to switch between different ones here, the session here like moves around and doesn't appear smooth". A hidden chat's view is let go after a while (session_chat_warm_pool.rs, islands/finishing.rs), a long one after a minute, and the next click built the chat up in front of the user: an empty pane with a bare chat box, then the box's pills, then the Inbox, then the messages. Now a view that goes leaves its last picture here (its newest rows, its Inbox, the box's text, which folds were open and where the reader was), the next view of that chat starts from it, and what it reads replaces the picture in one step once it is whole. A chat without one waits the same way, for a moment, so that it comes up in one step too.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_chat_core::TranscriptItem;
use gpui::{Context, Div, InteractiveElement as _, ListOffset, Styled as _, div};
use serde_json::{Value, json};
use web_time::Instant;

use super::pagination::row_ids;
use super::state::{FoldKeys, NativeChatConfig, NativeChatView};
use crate::app::gx_chat::DrainedFrame;
use crate::app::screenshot_mode::{account_emails_hidden, screenshot_mode_on};

/// How many chats leave one, and how much they all take, the oldest going first. The contents are
/// kept as text, which is smaller than what they are read into.
const PICTURES: usize = 16;
const PICTURES_BYTES: usize = 8 * 1024 * 1024;
/// The newest rows a picture has, which fill the tallest pane.
const ROWS: usize = 40;
/// The most rows it has for a reader who had scrolled up. Further up than that, the chat opens at
/// its end again.
const ROWS_WHEN_SCROLLED_UP: usize = 200;
/// How long a picture is good for.
const GOOD_FOR: Duration = Duration::from_secs(12 * 60 * 60);
/// How long a picture stays up while the contents come in without being whole.
const WAIT_BEHIND_PICTURE: Duration = Duration::from_millis(1_500);
/// A view that came back has what it missed by then.
const CATCHES_UP_WITHIN: Duration = Duration::from_millis(500);
/// How long a chat without one shows nothing but its chat box.
const WAIT_WITHOUT: Duration = Duration::from_millis(400);

thread_local! {
    /// Every view lives on the app's main thread.
    static LEFT: RefCell<VecDeque<LastPicture>> = const { RefCell::new(VecDeque::new()) };
}

struct LastPicture {
    chat: [String; 3],
    left_at: Instant,
    /// Whether account emails were hidden in it.
    without_emails: bool,
    /// Its [`Contents`].
    contents: Vec<u8>,
    /// Where the reader was, or `None` at the end.
    reader: Option<ListOffset>,
    draft: String,
    expanded: FoldKeys,
    collapsed: FoldKeys,
    code_wrap: Arc<HashMap<String, bool>>,
    code_expanded: Arc<HashSet<String>>,
    pane: gpui::Bounds<gpui::Pixels>,
    window_width: f32,
    stack_height: f32,
    dock_width: f32,
    /// How far its Inbox was scrolled.
    dock_scroll: gpui::Point<gpui::Pixels>,
    without_pills: bool,
}

/// The document a picture shows, its rows and their details.
type Contents = (Value, Vec<TranscriptItem>, Value);

/// What a chat that opens has read so far and does not show yet.
pub(crate) struct Opening {
    since: Instant,
    held: Vec<DrainedFrame>,
    from_picture: bool,
}

fn chat_of(config: &NativeChatConfig) -> Option<[String; 3]> {
    (config.page_box.is_none() && !config.session_id.is_empty()).then(|| {
        [
            config.machine_id.clone(),
            config.project_id.clone(),
            config.session_id.clone(),
        ]
    })
}

/// Whether a document has the chat's contents, not just that they are being read.
fn is_whole(snapshot: &Value) -> bool {
    snapshot["loadingStage"].is_null()
        && matches!(
            snapshot["status"].as_str(),
            Some("ready" | "working" | "empty")
        )
}

impl NativeChatView {
    /// Starts from the chat's last picture, and leaves the next one when the view goes.
    pub(super) fn open_on_last_picture(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = chat_of(&self.config).filter(|_| self.runtime.is_some()) else {
            return;
        };
        cx.on_release(|chat, _| chat.leave_last_picture()).detach();
        let left = LEFT.with_borrow_mut(|left| {
            if screenshot_mode_on() {
                left.clear();
            }
            let without_emails = account_emails_hidden();
            left.retain(|picture| {
                picture.left_at.elapsed() < GOOD_FOR && picture.without_emails == without_emails
            });
            let at = left.iter().position(|picture| picture.chat == chat)?;
            left.remove(at)
        });
        let from_picture = left.is_some_and(|picture| self.show_picture(picture));
        self.opening = Some(Opening {
            since: Instant::now(),
            held: Vec::new(),
            from_picture,
        });
        let wait = match from_picture {
            true => WAIT_BEHIND_PICTURE,
            false => WAIT_WITHOUT,
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| this.pump(cx));
        })
        .detach();
    }

    fn show_picture(&mut self, picture: LastPicture) -> bool {
        let Ok((snapshot, rows, details)) = serde_json::from_slice::<Contents>(&picture.contents)
        else {
            return false;
        };
        self.list.splice(0..0, rows.len());
        self.items = Arc::new(rows);
        if let Some(reader) = picture.reader {
            self.list.set_follow_mode(gpui::FollowMode::Normal);
            self.list.scroll_to(reader);
        }
        self.snapshot = Arc::new(snapshot);
        self.expanded = picture.expanded;
        self.collapsed = picture.collapsed;
        self.row_details = details;
        self.code_wrap = picture.code_wrap;
        self.code_expanded = picture.code_expanded;
        self.bounds.set(picture.pane);
        self.window_width = picture.window_width;
        self.composer_outer_height.set(picture.stack_height);
        self.board.dock_width.set(picture.dock_width);
        self.board.dock_scroll.set_offset(picture.dock_scroll);
        self.stack_room.keep_without_pills(picture.without_pills);
        self.without_emails = picture.without_emails;
        self.last_picture_draft = (!picture.draft.is_empty()).then(|| picture.draft.clone());
        self.draft = picture.draft;
        // The caret goes to the end of the text, where it is after any other restored draft.
        self.input_needs_sync = self.last_picture_draft.is_some();
        true
    }

    fn leave_last_picture(&mut self) {
        let Some(chat) = chat_of(&self.config) else {
            return;
        };
        let count = self.items.len();
        if count == 0 || !is_whole(&self.snapshot) || screenshot_mode_on() {
            return;
        }
        let top = self.list.logical_scroll_top();
        let scrolled_up = !self.list.is_following_tail();
        let first = match scrolled_up {
            // A few rows above, so the reader's row is not the first one there is.
            true if count - top.item_ix.min(count) <= ROWS_WHEN_SCROLLED_UP => top
                .item_ix
                .saturating_sub(10)
                .min(count.saturating_sub(ROWS)),
            _ => count.saturating_sub(ROWS),
        };
        let document = Arc::make_mut(&mut self.snapshot);
        let from = ghostex_gx_chat_core::transcript::quiet_view::keep_rows_from(document, first);
        let reader = (scrolled_up && top.item_ix >= from).then(|| ListOffset {
            item_ix: top.item_ix - from,
            offset_in_item: top.offset_in_item,
        });
        ghostex_gx_chat_core::extras::saved_copy::leave_out_what_may_be_over(document);
        // What lay over the chat is not there when it comes back.
        for key in [
            "subagent",
            "transcriptSearch",
            "resourceModal",
            "optionMenu",
            "suggestions",
            "rewind",
            "saveMarkdown",
            "contextEditor",
        ] {
            if let Some(over) = document.get_mut(key) {
                *over = Value::Null;
            }
        }
        let contents = (document, &self.items[from..], &self.row_details);
        let Ok(contents) = serde_json::to_vec(&contents) else {
            return;
        };
        let picture = LastPicture {
            chat,
            left_at: Instant::now(),
            without_emails: self.without_emails,
            contents,
            reader,
            draft: std::mem::take(&mut self.draft),
            expanded: std::mem::take(&mut self.expanded),
            collapsed: std::mem::take(&mut self.collapsed),
            code_wrap: Arc::clone(&self.code_wrap),
            code_expanded: Arc::clone(&self.code_expanded),
            pane: self.bounds.get(),
            window_width: self.window_width,
            stack_height: self.composer_outer_height.get(),
            dock_width: self.board.dock_width.get(),
            dock_scroll: self.board.dock_scroll.offset(),
            without_pills: self.stack_room.without_pills(),
        };
        LEFT.with_borrow_mut(|left| {
            left.retain(|other| other.chat != picture.chat);
            left.push_back(picture);
            let bytes = |left: &VecDeque<LastPicture>| {
                (left.iter().map(|picture| picture.contents.len())).sum::<usize>()
            };
            while left.len() > PICTURES || bytes(left) > PICTURES_BYTES {
                left.pop_front();
            }
        });
    }

    /// Takes what an opening chat has read and says what may be shown of it: nothing until it is
    /// whole. What it asks of the app is answered at once, because the rest of the reading waits
    /// for that.
    pub(super) fn hold_while_opening(
        &mut self,
        mut frame: DrainedFrame,
        cx: &mut Context<Self>,
    ) -> Option<DrainedFrame> {
        if self.opening.is_none() {
            return Some(frame);
        }
        let requests = frame.envelope["requests"].take();
        if let Some(envelope) = frame.envelope.as_object_mut() {
            envelope.remove("requests");
        }
        if requests.as_array().is_some_and(|asked| !asked.is_empty()) {
            let asks = DrainedFrame {
                envelope: json!({ "requests": requests }),
                items_splice: None,
                subagent_splice: None,
            };
            self.apply_output(asks, &mut None, cx);
        }
        if let Some(opening) = &mut self.opening {
            opening.held.push(frame);
        }
        None
    }

    /// Ends the opening once its contents are whole, or did not come in time, and hands over what
    /// was held, the rows already in place.
    pub(super) fn opening_ends(&mut self, cx: &mut Context<Self>) -> Option<Vec<DrainedFrame>> {
        let opening = self.opening.as_ref()?;
        let held = opening.held.iter().rev();
        let newest = held
            .map(|frame| &frame.envelope["snapshot"])
            .find(|snapshot| snapshot.is_object());
        // Nothing to put in the picture's place yet.
        let only_picture = opening.from_picture && newest.is_none();
        let wait = match opening.from_picture {
            true => WAIT_BEHIND_PICTURE,
            false => WAIT_WITHOUT,
        };
        let waits = only_picture || opening.since.elapsed() < wait;
        if waits && !newest.is_some_and(is_whole) && self.error.is_none() {
            return None;
        }
        let mut held = self.opening.take()?.held;
        let mut rows: Option<Vec<TranscriptItem>> = None;
        for frame in &mut held {
            if let Some(splice) = frame.items_splice.take() {
                let rows = rows.get_or_insert_default();
                let start = splice.start.min(rows.len());
                let end = start.saturating_add(splice.delete_count).min(rows.len());
                rows.splice(start..end, splice.items);
            }
        }
        self.replace_picture_rows(rows.unwrap_or_default());
        // What is different from the picture changed while nobody looked, and does not move now.
        self.nothing_moves_for_what_came_meanwhile();
        cx.notify();
        Some(held)
    }

    /// The chat still shows its last picture. That takes no answers, by click or by key: what it
    /// asks may be answered already, and an approval's answer says no more than yes or no, so it
    /// would go to whatever the agent asks by now.
    pub(super) fn shows_last_picture(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|opening| opening.from_picture)
    }

    pub(super) fn last_picture_cover(&self) -> Option<Div> {
        self.shows_last_picture()
            .then(|| div().absolute().inset_0().block_mouse_except_scroll())
    }

    /// The rows that were read, in place of the picture's. Those the picture had keep their place
    /// and their measured height.
    fn replace_picture_rows(&mut self, rows: Vec<TranscriptItem>) {
        let anchor = self.transcript_anchor_key();
        let shown = std::mem::replace(&mut self.items, Arc::new(rows));
        let same_row = |a: &TranscriptItem, b: &TranscriptItem| {
            row_ids(a)
                .first()
                .is_some_and(|id| row_ids(b).first() == Some(id))
        };
        let above = shown
            .first()
            .and_then(|first| self.items.iter().position(|row| same_row(first, row)))
            .filter(|above| {
                let below = self.items.get(*above..).unwrap_or_default();
                below.len() >= shown.len() && shown.iter().zip(below).all(|(a, b)| same_row(a, b))
            });
        let Some(above) = above else {
            self.splice_transcript_keyed(0, shown.len(), self.items.len(), anchor);
            return;
        };
        let added = self.items.len() - above - shown.len();
        self.splice_transcript(shown.len(), shown.len(), added);
        for (at, (before, now)) in shown.iter().zip(&self.items[above..]).enumerate() {
            if before != now {
                self.list.remeasure_items(at..at + 1);
            }
        }
        self.splice_transcript(0, 0, above);
    }

    /// What is different in the next frame changed while nobody looked: it is drawn as it stands.
    fn nothing_moves_for_what_came_meanwhile(&self) {
        self.disclosure_motion.borrow_mut().forget_drawn();
        self.replies_came_out_of_sight();
        self.pills_strip.at_once.set(true);
    }

    /// The pane is on screen again. Until its view has what it missed meanwhile, a fold that turns
    /// out open or shut changed out of sight, and is drawn as it stands.
    pub(super) fn came_back(&mut self) {
        self.back_since = Some(Instant::now());
        self.nothing_moves_for_what_came_meanwhile();
    }

    pub(super) fn caught_up_after_coming_back(&mut self) {
        if self
            .back_since
            .take()
            .is_some_and(|back| back.elapsed() < CATCHES_UP_WITHIN)
        {
            self.nothing_moves_for_what_came_meanwhile();
        }
    }

    /// The text the user put in the chat box before it was ready. What its picture put there is not
    /// theirs, unless they went on from it, and then it is all there is.
    pub(super) fn early_text(&mut self, in_box: Option<String>) -> (Option<String>, bool) {
        match self.last_picture_draft.take() {
            Some(shown) => (in_box.filter(|text| *text != shown), true),
            None => (in_box, false),
        }
    }
}
