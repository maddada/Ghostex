//! Search in the Inbox: the button in its header, the field it turns into, and what the typed words
//! find by title, in the list's place. The GPUI web build compiles this file too.
//!
//! CDXC:Inbox 2026-12-30 DECISION:
//! User: "i want a button here to be able to search all my inbox please", "preferably i can search here in my already answered live pages too", "just need to search title nothing inside for now by quickly typing". A search button stands left of the Inbox label; a click turns it into a field with the keyboard in it, and every letter filters. What is open comes first, then what was answered, seen or dismissed, newest first, each with a quiet word and its time. Folded sections hide nothing from it. Escape or its X closes the search and leaves the Inbox open.
//!
//! The titles are read once per document (`Index`) and matched here, so no letter waits for the
//! core or gxserver; the core adds what is older than a day only while the search is open
//! (gx-chat-core `extras::inbox_search`).

use super::{
    appearance::ChatAppearance,
    chat_text_look::PROSE_LINE_HEIGHT,
    row_rest::AGE_WIDTH,
    state::NativeChatView,
    transcript::text,
    work_cards::{self, DOCK_GAP, DOCK_ROW_PAD_X},
};
use crate::app::{
    element::RowKinds, native_chat::cursor::ChatCursor as _, screenshot_mode::mask_for_screen,
};
use ghostex_gx_chat_core::{extras::inbox_search as core, transcript::message_time::age_label};
use ghostex_gx_core::text_search::{fold_into, folded_terms, highlights};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px, svg,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Weak};

/// What the bar's status keeps while the field stands beside it (unscaled): its mark.
pub(super) const STATUS_WIDTH: f32 = 40.0;
const ROW_PAD_Y: f32 = 6.0;
/// The least rows the list has room for, in an Inbox that was open and in one the button opened.
const LEAST_ROWS: usize = 4;
const LEAST_ROWS_OPENED: usize = 6;

/// How wide the field is in a bar of `bar` (both unscaled).
pub(super) fn field_width(bar: f32) -> f32 {
    (bar * 0.42).clamp(120.0, 260.0)
}

fn row_height() -> f32 {
    PROSE_LINE_HEIGHT + 2.0 * ROW_PAD_Y
}

pub(super) struct InboxSearch {
    input: Entity<InputState>,
    _heard: Subscription,
    /// The highlighted result, by its key; the first one until the arrows move it.
    selected: Option<String>,
    scroll: ScrollHandle,
    /// How tall the list was when the search opened, and the least rows it makes room for: it
    /// stays that tall, so the field never moves while typing.
    height: f32,
    least_rows: usize,
    /// When the core was last asked for the older rows.
    asked: web_time::Instant,
    found: RefCell<Option<Rc<Found>>>,
}

/// Where a row of the index stands in the document.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Pings,
    Statuses,
    InProgress,
    Snoozed,
    Recent,
    Done,
    Older,
    Past,
}

impl Part {
    fn rows(self, snapshot: &Value) -> &Value {
        let dock = &snapshot["workDock"];
        match self {
            Part::Pings => &dock["rows"],
            Part::Statuses => &dock["statuses"]["rows"],
            Part::InProgress => &dock["beingBuilt"]["panel"]["entries"],
            Part::Snoozed => &dock["snoozed"],
            Part::Recent => &dock["recent"],
            Part::Done => &dock["done"],
            Part::Older => &dock["older"],
            Part::Past => &snapshot["inboxPast"],
        }
    }

    fn open(self) -> bool {
        matches!(
            self,
            Part::Pings | Part::Statuses | Part::InProgress | Part::Snoozed
        )
    }
}

struct Item {
    part: Part,
    index: usize,
    key: String,
    title: String,
    folded: String,
}

impl Item {
    fn row<'a>(&self, snapshot: &'a Value) -> &'a Value {
        &self.part.rows(snapshot)[self.index]
    }
}

/// Every title there is to find in one document, in the order the results stand.
struct Index {
    snapshot: Weak<Value>,
    items: Vec<Item>,
}

impl Index {
    fn read(snapshot: &Arc<Value>) -> Self {
        let mut listed: HashSet<String> = HashSet::new();
        let mut keys: HashSet<String> = HashSet::new();
        let mut open = Vec::new();
        let mut settled: Vec<(i64, Item)> = Vec::new();
        for part in [
            Part::Pings,
            Part::Statuses,
            Part::InProgress,
            Part::Snoozed,
            Part::Recent,
            Part::Done,
            Part::Older,
            Part::Past,
        ] {
            let rows = part.rows(snapshot).as_array().into_iter().flatten();
            for (index, row) in rows.enumerate() {
                let raw = text(row, "title");
                let title = raw.strip_prefix("Withdrawn \u{b7} ").unwrap_or(&raw);
                let key = Some(text(row, "key"))
                    .filter(|key| !key.is_empty())
                    .unwrap_or_else(|| format!("{}:{index}", text(row, "id")));
                // A page or form stands once, where it was found first: open before settled.
                // A one-click question names its form only in its reply.
                let ids: Vec<String> = [&row["pageId"], &row["open"]["id"], &row["reply"]["form"]]
                    .into_iter()
                    .filter_map(|id| Some(id.as_str()?.to_ascii_lowercase()))
                    .filter(|id| !id.is_empty())
                    .collect();
                if title.trim().is_empty()
                    || ids.iter().any(|id| listed.contains(id))
                    || !keys.insert(key.clone())
                {
                    continue;
                }
                listed.extend(ids);
                let mut folded = String::new();
                fold_into(title, &mut folded);
                let item = Item {
                    part,
                    index,
                    key,
                    title: title.to_string(),
                    folded,
                };
                if part.open() {
                    open.push(item);
                } else {
                    settled.push((row["at"].as_i64().unwrap_or(0), item));
                }
            }
        }
        settled.sort_by(|left, right| right.0.cmp(&left.0));
        open.extend(settled.into_iter().map(|(_, item)| item));
        Self {
            snapshot: Arc::downgrade(snapshot),
            items: open,
        }
    }
}

struct Found {
    index: Rc<Index>,
    query: String,
    terms: Vec<String>,
    hits: Vec<usize>,
}

impl Found {
    fn item(&self, hit: usize) -> &Item {
        &self.index.items[self.hits[hit]]
    }

    fn selected(&self, key: Option<&str>) -> usize {
        key.and_then(|key| (0..self.hits.len()).find(|hit| self.item(*hit).key == key))
            .unwrap_or(0)
    }
}

impl NativeChatView {
    pub(super) fn inbox_search_input(&self) -> impl Iterator<Item = &Entity<InputState>> {
        self.board.inbox_search.iter().map(|search| &search.input)
    }

    /// The button's click: opens the Inbox when it is folded, and the field with the keyboard in it.
    fn open_inbox_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let in_panel = self.inbox_in_panel();
        let folded = in_panel
            || self.effective_dock_hidden()
            || self.board.dock_folded_for_room && !self.board.dock_peeked;
        if in_panel {
            // As a click on the bar does: the Work panel closes and the Inbox opens here.
            self.bring_inbox_to_chat(cx);
        } else {
            self.show_inbox(cx);
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search Inbox"));
        let heard = cx.subscribe_in(&input, window, |chat, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(search) = &mut chat.board.inbox_search {
                    search.selected = None;
                    search.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
                }
                chat.notify_composer(cx);
            }
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        self.board.inbox_focus = None;
        self.board.inbox_search = Some(InboxSearch {
            input,
            _heard: heard,
            selected: None,
            scroll: ScrollHandle::new(),
            height: self.board.inbox_list_height.get(),
            least_rows: if folded {
                LEAST_ROWS_OPENED
            } else {
                LEAST_ROWS
            },
            asked: web_time::Instant::now(),
            found: RefCell::new(None),
        });
        self.invoke(json!({ "type": "inboxSearch", "open": true }), cx);
        self.notify_composer(cx);
    }

    /// The user's close: puts the search away and the keyboard back in the chat box. The Inbox stays
    /// as it is.
    pub(super) fn close_inbox_search(&mut self, cx: &mut Context<Self>) {
        if self.board.inbox_search.take().is_none() {
            return;
        }
        self.focus_requested = true;
        self.invoke(json!({ "type": "inboxSearch", "open": false }), cx);
        self.notify_composer(cx);
    }

    /// Puts the search away while drawing, when the Inbox it stands in is folded or not shown. The
    /// keyboard goes to the chat box only from the search's own field, never from another place.
    pub(super) fn drop_inbox_search(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(search) = self.board.inbox_search.take() else {
            return;
        };
        if search.input.read(cx).focus_handle(cx).is_focused(window) {
            self.focus_requested = true;
        }
        self.invoke(json!({ "type": "inboxSearch", "open": false }), cx);
    }

    /// The arrows, Enter and Escape while the field has the keyboard.
    pub(super) fn inbox_search_key_down(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let focused = self
            .inbox_search_input()
            .any(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if !focused || event.keystroke.modifiers.modified() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.close_inbox_search(cx),
            "down" => self.move_inbox_search(1, cx),
            "up" => self.move_inbox_search(-1, cx),
            "enter" => {
                let search = self.board.inbox_search.as_ref();
                let key = search.and_then(|search| search.selected.clone());
                self.open_inbox_search_hit(key.as_deref(), window, cx);
            }
            _ => return false,
        }
        true
    }

    fn move_inbox_search(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(found) = self.inbox_search_found(cx) else {
            return;
        };
        let step = row_height() * ChatAppearance::current(&self.snapshot).scale;
        let Some(search) = &mut self.board.inbox_search else {
            return;
        };
        if found.hits.is_empty() {
            return;
        }
        let at = found.selected(search.selected.as_deref()) as isize + by;
        let at = at.rem_euclid(found.hits.len() as isize) as usize;
        search.selected = Some(found.item(at).key.clone());
        // Its row in view, wherever it is in the list: only the rows on screen are built.
        let seen = search.scroll.bounds().size.height.as_f32();
        let (top, offset) = (at as f32 * step, -search.scroll.offset().y.as_f32());
        let offset = offset.min(top).max(top + step - seen);
        search.scroll.set_offset(gpui::point(px(0.0), px(-offset)));
        self.notify_composer(cx);
    }

    /// What the typed words find, `None` with nothing typed.
    fn inbox_search_found(&self, cx: &gpui::App) -> Option<Rc<Found>> {
        let search = self.board.inbox_search.as_ref()?;
        let query = search.input.read(cx).value().trim().to_string();
        let mut kept = search.found.borrow_mut();
        let fresh = kept
            .as_ref()
            .filter(|found| found.index.snapshot.as_ptr() == Arc::as_ptr(&self.snapshot));
        if let Some(found) = fresh.filter(|found| found.query == query) {
            return (!found.terms.is_empty()).then(|| found.clone());
        }
        let index = match fresh {
            Some(found) => found.index.clone(),
            None if query.is_empty() => return None,
            None => Rc::new(Index::read(&self.snapshot)),
        };
        let terms = folded_terms(&query);
        let hits = match terms.is_empty() {
            true => Vec::new(),
            false => (index.items.iter().enumerate())
                .filter(|(_, item)| terms.iter().all(|term| item.folded.contains(term.as_str())))
                .map(|(at, _)| at)
                .collect(),
        };
        let found = Rc::new(Found {
            index,
            query,
            terms,
            hits,
        });
        *kept = Some(found.clone());
        (!found.terms.is_empty()).then_some(found)
    }

    /// How tall the Inbox's list is while the search is open, at most `most`.
    pub(super) fn inbox_search_height(&self, most: f32, s: f32) -> Option<f32> {
        let search = self.board.inbox_search.as_ref()?;
        let least = search.least_rows as f32 * row_height() * s;
        Some(search.height.max(least).min(most))
    }

    /// The results in the list's place, `None` with nothing typed.
    pub(super) fn inbox_search_results(
        &mut self,
        height: Option<f32>,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let height = height?;
        let there = self.snapshot["inboxPast"].is_array();
        // Another window of this chat may have closed its own search, and the older rows with it.
        if let Some(search) = &mut self.board.inbox_search
            && !there
            && search.asked.elapsed().as_secs() >= 2
        {
            search.asked = web_time::Instant::now();
            self.invoke(json!({ "type": "inboxSearch", "open": true }), cx);
        }
        let found = self.inbox_search_found(cx)?;
        let search = self.board.inbox_search.as_ref()?;
        let s = p.scale;
        let frame = div()
            .id("inbox-search-results")
            .w_full()
            .min_w_0()
            .min_h_0()
            .h(px(height))
            .overflow_y_scroll()
            .track_scroll(&search.scroll)
            .flex()
            .flex_col()
            // As the list it stands for: a marked row ends at the card's rounded bottom corners.
            .overflow_x_hidden()
            .rounded_b(px(12.0 * s - 1.0));
        if found.hits.is_empty() {
            return Some(
                frame
                    .when(there, |frame| {
                        frame.child(
                            div()
                                .px(px(DOCK_ROW_PAD_X * s))
                                .py(px(ROW_PAD_Y * s))
                                .text_color(p.muted)
                                .child(ghostex_i18n::tr("Nothing found")),
                        )
                    })
                    .into_any_element(),
            );
        }
        let selected = found.selected(search.selected.as_deref());
        let kinds = RowKinds::alike(work_cards::SEARCH, found.hits.len());
        let now_ms = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |now| now.as_millis() as i64);
        let rows = self.lines_on_screen(kinds, None, p, cx, move |chat, hit, p, cx| {
            chat.inbox_search_row(&found, hit, hit == selected, now_ms, p, cx)
        });
        Some(
            frame
                .child(div().w_full().min_w_0().flex_shrink_0().child(rows))
                .into_any_element(),
        )
    }

    fn inbox_search_row(
        &self,
        found: &Rc<Found>,
        hit: usize,
        selected: bool,
        now_ms: i64,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let item = found.item(hit);
        let row = item.row(&self.snapshot);
        let open = item.part.open();
        let word = match item.part {
            Part::Pings | Part::Statuses => "",
            Part::InProgress => "In progress",
            Part::Snoozed => "Snoozed",
            _ => core::word_of(row),
        }
        .to_string();
        let picture = |icon: gpui::SharedString, color: gpui::Hsla| {
            svg()
                .path(icon)
                .flex_shrink_0()
                .size(px(13.0 * s))
                .text_color(color)
                .into_any_element()
        };
        let mark = match item.part {
            Part::Pings | Part::Snoozed => {
                let (icon, color) = work_cards::dock_row_mark(row, p);
                picture(icon, color)
            }
            Part::Statuses => {
                let finished = row["section"] == "finished";
                let (icon, color) = super::inbox_statuses::status_row_mark(row, finished, p);
                picture(icon.into(), color)
            }
            // The dot its own row starts with, in the room of the others' icons.
            Part::InProgress => div()
                .flex_shrink_0()
                .size(px(13.0 * s))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(7.0 * s))
                        .rounded_full()
                        .bg(super::being_built::state_dot(&text(row, "dot"), p)),
                )
                .into_any_element(),
            _ => {
                let (icon, color) = super::recent_panel::recent_row_mark(row, p);
                let settled = matches!(word.as_str(), "Answered" | "Seen" | "Done" | "Allowed");
                let color = if settled || word == "Denied" {
                    color
                } else {
                    p.card_muted
                };
                picture(icon.into(), color)
            }
        };
        let age = match row["at"].as_i64().filter(|at| !open && *at > 0) {
            Some(at) => age_label(now_ms, at),
            None => text(row, "age"),
        };
        // Broadcast mode's dots stand elsewhere than the letters they cover, so nothing is marked.
        let shown = mask_for_screen(&item.title).into_owned();
        let spoken = if word.is_empty() {
            shown.clone()
        } else {
            format!("{shown}, {word}")
        };
        let title = if shown == item.title {
            let (yellow, _) = super::search::search_highlight_colors(p);
            let style = gpui::HighlightStyle {
                background_color: Some(yellow),
                ..Default::default()
            };
            let marks = highlights(&shown, &found.terms);
            gpui::StyledText::new(shown)
                .with_highlights(marks.into_iter().map(|[from, to]| (from..to, style)))
        } else {
            gpui::StyledText::new(shown)
        };
        let clicked = item.key.clone();
        div()
            .id(("inbox-search-row", hit))
            .role(gpui::Role::Button)
            .aria_label(spoken)
            .aria_selected(selected)
            .w_full()
            .min_w_0()
            .h(px(row_height() * s))
            .px(px(DOCK_ROW_PAD_X * s))
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .chat_cursor_pointer()
            .map(|line| match selected {
                true => line.bg(p.foreground.opacity(0.07)),
                false => line.hover(|style| style.bg(p.foreground.opacity(0.04))),
            })
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if open { p.foreground } else { p.card_muted })
                    .child(title),
            )
            .when(!word.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.muted)
                        .child(word),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .min_w(px(AGE_WIDTH * s))
                    .flex()
                    .justify_end()
                    .text_color(p.muted)
                    .child(age),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_inbox_search_hit(Some(&clicked), window, cx);
            }))
            .into_any_element()
    }

    /// Opens the result `key`, or the first, as a click on its own row does. It is looked up again:
    /// the document may have moved on since the row was drawn.
    fn open_inbox_search_hit(
        &mut self,
        key: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(found) = self.inbox_search_found(cx) else {
            return;
        };
        let hit = match key {
            Some(key) => (0..found.hits.len()).find(|hit| found.item(*hit).key == key),
            None => (!found.hits.is_empty()).then_some(0),
        };
        let Some(hit) = hit else {
            return;
        };
        let item = found.item(hit);
        if let Some(search) = &mut self.board.inbox_search {
            search.selected = Some(item.key.clone());
        }
        let snapshot = self.snapshot.clone();
        let row = item.row(&snapshot);
        let open = row["open"].clone();
        match item.part {
            Part::Statuses if row["review"].is_object() => {
                let command = match row["note"] == true {
                    true => Value::Null,
                    false => open,
                };
                self.open_review_row(row, command, window, cx);
            }
            Part::Statuses if row["note"] != true => self.open_work_target(open, window, cx),
            Part::Pings | Part::Snoozed
                if super::inbox_blocked::dock_row_opens_directly(row)
                    && !row["notice"].is_object() =>
            {
                self.open_work_target(open, window, cx);
            }
            Part::InProgress if row["thread"].is_object() => self.invoke(row["thread"].clone(), cx),
            Part::InProgress if open["type"] == "openResource" => {
                self.open_work_target(open, window, cx);
            }
            Part::InProgress if open.is_object() => {
                let id = text(&open, "id");
                self.open_being_built_panel(open, &id, cx);
            }
            Part::InProgress => {}
            Part::Recent | Part::Older | Part::Past if text(row, "kind") != "finished" => {
                self.open_recent_row(row, window, cx);
            }
            _ => self.open_dock_ask_modal(&item.key, window, cx),
        }
    }

    /// The header's search button, or the field in its place.
    pub(super) fn work_dock_search(
        &self,
        searching: bool,
        width: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const LABEL: &str = "Search Inbox";
        let s = p.scale;
        let Some(search) = self.board.inbox_search.as_ref().filter(|_| searching) else {
            return super::inbox_pings::dock_header_icon_button(
                "work-dock-search",
                "titlebar/search.svg",
                LABEL,
                p,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.open_inbox_search(window, cx);
            }))
            .into_any_element();
        };
        div()
            .id("work-dock-search-field")
            .role(gpui::Role::Search)
            .aria_label(LABEL)
            .flex_shrink_0()
            .w(px(width * s))
            .h(px(24.0 * s))
            .pl(px(6.0 * s))
            .pr(px(2.0 * s))
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .rounded(px(6.0 * s))
            .border_1()
            .border_color(p.input_border)
            .cursor_text()
            // The bar around it folds the Inbox at a click.
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                if let Some(input) = this.inbox_search_input().next().cloned() {
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
            }))
            .child(
                svg()
                    .path("titlebar/search.svg")
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&search.input)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .w_full()
                        .p_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.primary)
                        .placeholder_color(p.muted.opacity(0.6))
                        .caret_color(p.foreground),
                ),
            )
            .child(
                super::inbox_pings::dock_header_icon_button(
                    "work-dock-search-close",
                    "titlebar/x.svg",
                    "Close search",
                    p,
                )
                .size(px(18.0 * s))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_inbox_search(cx);
                })),
            )
            .into_any_element()
    }
}
