//! The Resources pill's list (chat_pills.rs draws the pill; a click opens it, a second click or
//! Escape closes it, and the ? pill never opens it): every question form, page and chart in the
//! chat, under the All / Html / Q&A / Charts filter (a small dropdown on the header's line) and a search field, in
//! two folding sections (Unanswered, then Earlier for everything else), each row jumping to its card. The sections, their rows and their order are the core's
//! (`openQuestions.sections`,
//! packages/gx-chat-core/src/questions/open_questions/, where the user's decision lives); this
//! folds its sections and draws it in the pills' menu window
//! (`option_menu/pill_menu.rs`), in the Links card's section look (native_sidebar/links_list.rs).
//!
//! CDXC:SessionChat 2026-10-27 SEE-ALSO:
//! The phone draws the same list in apps/mobile/app/src/chat/native/cards/ChatPills.tsx (`QuestionsMenu`). Change them together.

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontFeatures, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px, svg,
};
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::{Value, json};
use std::collections::HashSet;

/// The list's id among the pill menus, and its trigger's.
pub(super) const QUESTIONS_MENU: &str = "resources";
pub(super) const QUESTIONS_TRIGGER: &str = "chat-pill-resources";
pub(super) const QUESTIONS_MENU_WIDTH: f32 = 520.0;

/// One section header, one row and the list's cap, unscaled: fixed, so the menu knows its height
/// before it opens.
const SECTION_HEIGHT: f32 = 26.0;
const ROW_HEIGHT: f32 = 30.0;
const LIST_MAX: f32 = 380.0;

/// How often an open list redraws so its ages stay current.
const AGE_REFRESH: std::time::Duration = std::time::Duration::from_secs(30);

/// The groups that start folded: none (the list has two, Unanswered and Earlier).
fn folded_by_default(_section: &str) -> bool {
    false
}

/// A row's hover tooltip: its title and the full date and time it was asked. No Q numbers
/// anywhere in the list (user, 2026-10-28: "lets also not show the Q numbers in the question
/// tooltip when hovering on them").
fn row_tooltip(row: &Value) -> String {
    let thread = text(row, "thread");
    let posted_in = if thread.is_empty() {
        String::new()
    } else {
        format!("Posted by {thread}")
    };
    [text(row, "title"), posted_in, text(row, "timeTitle")]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// How long ago a row was asked, worded as of `now_ms` from its `atMs`; the document's own `age`
/// when the row carries no stamp (it was worded when the document was built).
fn row_age(row: &Value, now_ms: i64) -> String {
    match row["atMs"].as_i64() {
        Some(at) => ghostex_gx_chat_core::transcript::message_time::age_label(now_ms, at),
        None => text(row, "age"),
    }
}

/// What a row's snooze button does: opens the Snooze lengths on a form or page still waiting
/// (`None`), and brings a snoozed one back. It sends what the question cards' own button sends, so
/// the cards and the list agree. `status` is the row's (gx-chat-core `QuestionListRow::status`);
/// other rows (answered, withdrawn, pages and charts that ask nothing) offer none.
fn later_action(status: &str, kind: &str, id: &str) -> Option<(&'static str, Option<Value>)> {
    if kind == "chart" {
        return None;
    }
    match status {
        "waiting" | "unread" | "opened" => Some(("Snooze", None)),
        "later" => Some((
            super::page_card::BRING_BACK,
            Some(json!({"type": "questionForLater", "id": id, "later": false})),
        )),
        _ => None,
    }
}

/// The word a row carries before its age (a snoozed form or page says `snoozed_word`): "Canceled" on
/// one the reader removed without answering, "Seen" on a page that only waited to be seen and is
/// done with (gx-chat-core `SEEN_STATUS`).
fn status_label(status: &str) -> Option<&'static str> {
    match status {
        "seen" => Some("Seen"),
        "canceled" => Some("Canceled"),
        _ => None,
    }
}

/// The second button of a snoozed row: removes the question without answering it
/// (`questionRemove`, gx-chat-core questions/later.rs). Only a snoozed form or page gets it.
fn remove_action(status: &str, kind: &str, id: &str) -> Option<(&'static str, Value)> {
    (status == "later" && kind != "chart").then(|| {
        (
            "Remove without answering",
            json!({"type": "questionRemove", "id": id}),
        )
    })
}

/// A row's hover button is this wide, with this gap between two of them.
const BUTTON_SIZE: f32 = 22.0;
const BUTTON_GAP: f32 = 2.0;

/// The list's folding, per chat.
#[derive(Default)]
pub(super) struct QuestionList {
    /// The sections the reader folded or opened against their default.
    toggled: HashSet<String>,
    /// "Show more" was clicked, so scrolling to the bottom adds the next page by itself; cleared
    /// when the list closes or its filter changes.
    auto_more: std::cell::Cell<bool>,
    /// The filter the list was last drawn under, which `auto_more` belongs to.
    auto_filter: std::cell::RefCell<String>,
    /// The `remaining` an automatic page was last asked at, so one stay at the bottom asks once.
    auto_asked_at: std::cell::Cell<Option<u64>>,
    /// The list's scroll position, which the bottom check reads.
    scroll: gpui::ScrollHandle,
    /// Redraws the open list every 30 s so the ages on its rows keep up (dropped with the list).
    tick: Option<gpui::Task<()>>,
    /// The search field, made in the menu's own window when the list opens, and that window.
    search: Option<(Entity<InputState>, gpui::WindowId, gpui::Subscription)>,
    /// The query the list was last drawn for: a new one starts from the top.
    shown_query: std::cell::RefCell<String>,
    /// The tallest the rows were since the list opened, unscaled: searching keeps that height, so
    /// the field stays where it is while the results shrink under it.
    held: std::cell::Cell<f32>,
    /// Every listed row and how far down it starts (unscaled), and the scale, as last drawn.
    rows_at: std::cell::RefCell<Vec<(String, f32)>>,
    scale: std::cell::Cell<f32>,
    /// What was open in the list when it closed, until it is drawn again.
    left: std::cell::RefCell<Option<LeftAt>>,
    /// The open list stays while what a row opened is read (`keep_question_list_open`).
    pub(super) stays: bool,
    /// The row marked "Last opened" as the reader last saw it or clicked it.
    opened_seen: std::cell::RefCell<Option<String>>,
    /// The filter dropdown's trigger, in screen space, which its pick list opens below.
    filter_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
}

/// The place a closed list goes back to: the first row in view and how far it was scrolled past, so
/// rows that arrive on top meanwhile don't move the ones being read. No row at the very top, where
/// a list opened again shows what is new.
struct LeftAt {
    row: Option<(String, f32)>,
}

/// The search field above the rows, and the gap under it.
const SEARCH_HEIGHT: f32 = 30.0;
const SEARCH_SPACE: f32 = SEARCH_HEIGHT + 6.0;

impl QuestionList {
    /// The rows' height to draw for rows `height` tall (`held`).
    fn held_height(&self, open: &Value, height: f32) -> f32 {
        if text(open, "query").trim().is_empty() {
            self.held.set(height);
            height
        } else {
            height.max(self.held.get())
        }
    }

    fn folded(&self, section: &str) -> bool {
        folded_by_default(section) ^ self.toggled.contains(section)
    }

    /// Whether `section` (a section of the document's `openQuestions`) hides its rows. A group
    /// drawn without a header (alone under a filter, e.g. Starred) is never folded: a fold the
    /// reader set under All would otherwise hide its rows with no header to open them again.
    fn section_folded(&self, section: &Value) -> bool {
        !text(section, "title").is_empty() && self.folded(&text(section, "id"))
    }
}

/// The list's content height (unscaled) for `open` (the document's
/// `openQuestions`), or `None` when the chat has nothing to list.
pub(super) fn questions_menu_height(open: &Value, list: &QuestionList) -> Option<f32> {
    if open["total"].as_u64().unwrap_or(0) == 0 {
        return None;
    }
    let sections = open["sections"].as_array().cloned().unwrap_or_default();
    if sections.is_empty() {
        // The picked filter or the search has nothing: one line says so.
        return Some(
            super::chat_pills::MENU_HEADER_HEIGHT
                + super::chat_pills::MENU_SECTION_GAP
                + SEARCH_SPACE
                + list.held_height(open, ROW_HEIGHT),
        );
    }
    // Each group's own "Show more" row sits under its rows while the core cut some, and a folded
    // group shows none.
    let rows: f32 = sections
        .iter()
        .map(|section| {
            let shown = if list.section_folded(section) {
                0
            } else {
                section["rows"].as_array().map_or(0, Vec::len)
            };
            // A group with no title (Earlier, alone) has no header line.
            let header = if text(section, "title").is_empty() {
                0.0
            } else {
                SECTION_HEIGHT
            };
            let more = if !list.section_folded(section)
                && section["remaining"].as_u64().unwrap_or(0) > 0
            {
                ROW_HEIGHT
            } else {
                0.0
            };
            more + header + shown as f32 * ROW_HEIGHT
        })
        .sum::<f32>();
    Some(
        super::chat_pills::MENU_HEADER_HEIGHT
            + super::chat_pills::MENU_SECTION_GAP
            + SEARCH_SPACE
            + list.held_height(open, rows.min(LIST_MAX)),
    )
}

/// The glyph of a row's snooze button: a clock to snooze it, the way back once it is.
fn later_icon(status: &str) -> &'static str {
    if status == "later" {
        "titlebar/arrow-back-up.svg"
    } else {
        "titlebar/clock.svg"
    }
}

/// What a row is, by its icon: an HTML page, a Q&A form or a chart.
fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "page" => "titlebar/file-type-html.svg",
        "chart" => "titlebar/chart-bar.svg",
        _ => "titlebar/list-check.svg",
    }
}

#[derive(Clone, Copy)]
enum QuestionListEntry {
    SectionHeader {
        section_idx: usize,
        folded: bool,
    },
    Row {
        section_idx: usize,
        row_idx: usize,
        headed: bool,
    },
    ShowMore {
        section_idx: usize,
        total: u64,
    },
}

/// The search field's look: History's (sent_history.rs).
fn question_search_field(input: &Entity<InputState>, p: &ChatAppearance) -> gpui::Div {
    let s = p.scale;
    div()
        .w_full()
        .flex_shrink_0()
        .h(px(SEARCH_HEIGHT * s))
        .flex()
        .items_center()
        .gap(px(6.0 * s))
        .rounded(px(8.0 * s))
        .border_1()
        .border_color(p.input_border)
        .bg(p.composer_background)
        .px(px(10.0 * s))
        .child(
            svg()
                .path("titlebar/search.svg")
                .size(px(14.0 * s))
                .flex_shrink_0()
                .text_color(p.muted),
        )
        .child(
            div().flex_1().min_w_0().child(
                Input::new(input)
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
}

impl NativeChatView {
    /// While the list is open, redraws it every 30 s: the ages on its rows are worded from the
    /// clock, not from a document change.
    pub(super) fn keep_question_ages_current(&mut self, cx: &mut Context<Self>) {
        self.question_list.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGE_REFRESH).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    /// The list went away: its refresh stops.
    pub(super) fn questions_menu_closed(&mut self, cx: &mut Context<Self>) {
        self.question_list.tick = None;
        self.question_list.search = None;
        self.question_list.stays = false;
        self.question_list.held.set(0.0);
        self.question_list.auto_more.set(false);
        self.question_list.auto_asked_at.set(None);
        // CDXC:SessionChat 2027-01-01 WHY: a list that only kept its place opened in the middle of
        // the older rows, and "why do i see these sorted the wrong way" (2026-12-24) was rows 25 to
        // 30 with the newer ones above, out of sight. So it started at the top until the user asked
        // for the place back (the DECISION on gx-chat-core's `reset_pages`): now the last opened row
        // is marked and the header offers Newest while newer rows are out of sight.
        let scale = self.question_list.scale.get().max(0.1);
        let past = -f32::from(self.question_list.scroll.offset().y) / scale;
        let row = (past > 1.0)
            .then(|| {
                let rows = self.question_list.rows_at.borrow();
                rows.iter()
                    .rfind(|(_, top)| *top <= past)
                    .or_else(|| rows.first())
                    .map(|(id, top)| (id.clone(), past - top))
            })
            .flatten();
        *self.question_list.left.borrow_mut() = Some(LeftAt { row });
        cx.notify();
    }

    /// Puts a list opened again where it was left, or to the row last opened when a page's
    /// Previous or Next moved on since (`stepPage`). One that stayed open follows them too.
    fn restore_question_list_place(&self, last_opened: Option<&str>, height: f32, s: f32) {
        let list = &self.question_list;
        let moved_on = last_opened != list.opened_seen.borrow().as_deref();
        *list.opened_seen.borrow_mut() = last_opened.map(str::to_string);
        let left = list.left.borrow_mut().take();
        if left.is_none() && !(list.stays && moved_on) {
            return;
        }
        let rows = list.rows_at.borrow();
        let top_of = |id: &str| rows.iter().find(|(row, _)| row == id).map(|(_, top)| *top);
        let mut past = match left {
            Some(left) => (left.row)
                .and_then(|(id, over)| Some(top_of(&id)? + over))
                .unwrap_or(0.0),
            None => -f32::from(list.scroll.offset().y) / s,
        };
        let shown = height.min(LIST_MAX);
        if moved_on
            && let Some(top) = last_opened.and_then(top_of)
            && (top < past || top + ROW_HEIGHT > past + shown)
        {
            past = top - (shown - ROW_HEIGHT) / 2.0;
        }
        let past = past.clamp(0.0, (height - shown).max(0.0));
        list.scroll.set_offset(gpui::point(px(0.0), px(-past * s)));
    }

    /// Back to the newest rows, in the header while the list is scrolled away from them.
    fn question_newest_button(&self, p: &ChatAppearance, cx: &Context<Self>) -> Option<AnyElement> {
        let s = p.scale;
        if self.question_list.scroll.offset().y > px(-ROW_HEIGHT * s) {
            return None;
        }
        Some(
            div()
                .id("chat-questions-newest")
                .role(gpui::Role::Button)
                .aria_label("Go to the newest")
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(4.0 * s))
                .h(px(24.0 * s))
                .px(px(6.0 * s))
                .rounded(px(5.0 * s))
                .text_size(px(13.0 * s))
                .text_color(p.card_muted)
                .chat_cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.06))
                        .text_color(p.foreground)
                })
                .child(
                    svg()
                        .path("titlebar/arrow-up.svg")
                        .size(px(13.0 * s))
                        .text_color(p.card_muted),
                )
                .child("Newest")
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.question_list
                        .scroll
                        .set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// Empties the search field, at its right end while something is typed.
    fn question_search_clear(
        &self,
        input: &Entity<InputState>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let input = input.clone();
        div()
            .id("chat-questions-search-clear")
            .role(gpui::Role::Button)
            .aria_label("Clear search")
            .flex_shrink_0()
            .size(px(BUTTON_SIZE * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0 * s))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.1)))
            .child(
                svg()
                    .path("titlebar/x.svg")
                    .size(px(13.0 * s))
                    .text_color(p.card_muted),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                input.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    state.focus(window, cx);
                });
                this.invoke(json!({"type": "questionListSearch", "text": ""}), cx);
            }))
            .into_any_element()
    }

    fn toggle_question_section(&mut self, section: String, cx: &mut Context<Self>) {
        if !self.question_list.toggled.remove(&section) {
            self.question_list.toggled.insert(section);
        }
        cx.notify();
    }

    /// Where a form or page stands in the list (`unanswered`, `later`, or its group's id): the
    /// question cards read it to offer Snooze or Bring back.
    pub(super) fn question_section_of(&self, id: &str) -> Option<String> {
        self.snapshot["openQuestions"]["sections"]
            .as_array()?
            .iter()
            .flat_map(|section| {
                section["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(move |row| (section, row))
            })
            .find(|(_, row)| row["id"] == id)
            .map(|(section, row)| match text(row, "status").as_str() {
                // A page that asks nothing is snoozed from its card too.
                "waiting" | "unread" | "opened" => "unanswered".to_string(),
                "later" => "later".to_string(),
                "canceled" => "canceled".to_string(),
                "seen" => "seen".to_string(),
                _ => text(section, "id"),
            })
    }

    pub(super) fn questions_menu_height(&self) -> Option<f32> {
        questions_menu_height(&self.snapshot["openQuestions"], &self.question_list)
    }

    /// The filter's small dropdown at the header's right end: the current pick and a chevron. It
    /// opens the chat menus' own pick list below it (the one a panel's select opens), with each
    /// filter's count.
    ///
    /// CDXC:SessionChat 2026-10-27 DECISION:
    /// User, of Chat Resources: "remove pill on the right, the icon on the left is enough indicator. and instead of tabs up top just do a small dropdown (should be top right of the pop up aligned with the header there". The All / Html / Q&A / Charts tabs became this dropdown on the header's line, and rows carry only their kind icon (no HTML / Q&A / Chart label). The phone does the same in ChatPills.tsx.
    fn question_list_filter_trigger(
        &self,
        open: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let filters = open["filters"].as_array().cloned().unwrap_or_default();
        let picked = text(open, "filter");
        let label = filters
            .iter()
            .find(|filter| text(filter, "id") == picked)
            .map(|filter| text(filter, "label"))
            .unwrap_or_else(|| "All".to_string());
        let bounds = self.question_list.filter_bounds.clone();
        let measured = bounds.clone();
        div()
            .id("chat-questions-filter")
            .role(gpui::Role::ComboBox)
            .aria_label(format!("Show: {label}"))
            .flex_shrink_0()
            .relative()
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .h(px(24.0 * s))
            .px(px(6.0 * s))
            .rounded(px(5.0 * s))
            .text_size(px(13.0 * s))
            .text_color(p.card_muted)
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.06))
                    .text_color(p.foreground)
            })
            .child(label)
            .child(
                svg()
                    .path("titlebar/chevron-down.svg")
                    .size(px(13.0 * s))
                    .text_color(p.card_muted),
            )
            .child(
                gpui::canvas(
                    move |rect: gpui::Bounds<gpui::Pixels>, _, _| measured.set(rect),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_question_list_filters(window, cx)
            }))
            .into_any_element()
    }

    /// The filter's pick list, below its trigger with their right edges lined up, so it opens
    /// leftwards inside the popup. Picking keeps the list up.
    ///
    /// CDXC:PlatformSupport 2026-11-29 WHY: the trigger's rect is kept in window coordinates and
    /// placed on screen at the click, because a window that only moved is not drawn again
    /// (gpui's `Window::moved`), so a screen rect measured while painting can be where the window
    /// used to be.
    fn open_question_list_filters(&mut self, window: &Window, cx: &mut Context<Self>) {
        let open = &self.snapshot["openQuestions"];
        let picked = text(open, "filter");
        let rows: Vec<Value> = open["filters"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|filter| {
                json!({
                    "label": filter["label"],
                    "detail": filter["count"].as_u64().unwrap_or(0).to_string(),
                    "checked": text(filter, "id") == picked,
                    "keepOpen": true,
                    "command": {"type": "questionListFilter", "filter": filter["id"]},
                })
            })
            .collect();
        let rect = self.question_list.filter_bounds.get();
        let anchor = gpui::Bounds::new(window.bounds().origin + rect.origin, rect.size);
        if let Some(menu) = self.option_menu.clone() {
            menu.update(cx, |menu, cx| {
                menu.open_select_list_right_aligned(rows, anchor, 160.0, 1, cx)
            });
        }
    }

    /// The search field, made once in the menu's own window, with the caret in it.
    fn question_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let here = window.window_handle().window_id();
        if let Some((input, made_in, _)) = &self.question_list.search {
            if *made_in == here {
                return input.clone();
            }
        }
        let query = text(&self.snapshot["openQuestions"], "query");
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Search");
            state.set_value(query, window, cx);
            state
        });
        // Words kept from last time come back selected, so typing starts a new search.
        #[cfg(not(ghostex_web))]
        crate::app::native_docs::actions::focus_and_select_all(&input, window);
        #[cfg(ghostex_web)]
        input.update(cx, |state, cx| state.focus(window, cx));
        let subscription =
            cx.subscribe_in(&input, window, |chat, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    chat.invoke(json!({"type": "questionListSearch", "text": query}), cx);
                }
            });
        self.question_list.search = Some((input.clone(), here, subscription));
        input
    }

    /// The list, drawn in the menu's window with this view's listeners.
    pub(super) fn questions_menu_body(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let snapshot = std::sync::Arc::clone(&self.snapshot);
        let open = &snapshot["openQuestions"];
        if open["total"].as_u64().unwrap_or(0) == 0 {
            return None;
        }
        let s = p.scale;
        let input = self.question_search_input(window, cx);
        let trigger = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .children(self.question_newest_button(p, cx))
            .child(self.question_list_filter_trigger(open, p, cx))
            .into_any_element();
        let header = super::chat_pills::pill_menu_header(
            "titlebar/question-mark.svg",
            "Chat Resources",
            text(open, "summary"),
            Some(trigger),
            p,
        );
        // A new filter or search starts again from the top and from one page.
        let filter = text(open, "filter");
        let query = text(open, "query");
        let searching = !query.trim().is_empty();
        if *self.question_list.auto_filter.borrow() != filter
            || *self.question_list.shown_query.borrow() != query
        {
            *self.question_list.auto_filter.borrow_mut() = filter;
            *self.question_list.shown_query.borrow_mut() = query;
            self.question_list.auto_more.set(false);
            self.question_list.auto_asked_at.set(None);
            self.question_list
                .scroll
                .set_offset(gpui::point(px(0.0), px(0.0)));
        }
        let sections = open["sections"].as_array();
        let sections_empty = sections.is_none_or(Vec::is_empty);
        // The rows still to come in the groups that are open: what scrolling to the bottom loads.
        let mut remaining: u64 = 0;
        let mut entries: Vec<QuestionListEntry> = Vec::new();
        let mut tops: Vec<f32> = Vec::new();
        let mut heights: Vec<f32> = Vec::new();
        let mut y = 0.0f32;
        let mut rows_at: Vec<(String, f32)> = Vec::new();
        if let Some(sections) = sections {
            for (section_idx, section) in sections.iter().enumerate() {
                let folded = self.question_list.section_folded(section);
                let headed = !section["title"].as_str().unwrap_or_default().is_empty();
                if headed {
                    entries.push(QuestionListEntry::SectionHeader {
                        section_idx,
                        folded,
                    });
                    tops.push(y);
                    heights.push(SECTION_HEIGHT);
                    y += SECTION_HEIGHT;
                }
                if !folded {
                    let row_count = section["rows"].as_array().map_or(0, Vec::len);
                    for row_idx in 0..row_count {
                        rows_at.push((text(&section["rows"][row_idx], "id"), y));
                        entries.push(QuestionListEntry::Row {
                            section_idx,
                            row_idx,
                            headed,
                        });
                        tops.push(y);
                        heights.push(ROW_HEIGHT);
                        y += ROW_HEIGHT;
                    }
                    // This group's own Show all, under its own rows.
                    let left = section["remaining"].as_u64().unwrap_or(0);
                    remaining += left;
                    if left > 0 {
                        let total = section["count"].as_u64().unwrap_or(left);
                        entries.push(QuestionListEntry::ShowMore { section_idx, total });
                        tops.push(y);
                        heights.push(ROW_HEIGHT);
                        y += ROW_HEIGHT;
                    }
                }
            }
        }
        *self.question_list.rows_at.borrow_mut() = rows_at;
        self.question_list.scale.set(s);
        self.restore_question_list_place(open["lastOpened"].as_str(), y, s);
        let clear = searching.then(|| self.question_search_clear(&input, p, cx));
        let mut list = div()
            .id("chat-questions-list")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .max_h(px(LIST_MAX * s))
            .overflow_y_scroll()
            .track_scroll(&self.question_list.scroll);
        if sections_empty {
            list = list.child(
                div()
                    .h(px(ROW_HEIGHT * s))
                    .flex()
                    .items_center()
                    .px(px(4.0 * s))
                    .text_size(px(13.0 * s))
                    .text_color(p.card_muted)
                    .child(if searching {
                        "Nothing matches."
                    } else {
                        "Nothing of this kind in this chat yet."
                    }),
            );
        } else {
            let chat = cx.weak_entity();
            let appearance = p.clone();
            let total_height = px(y * s);
            let virtual_rows = gpui::canvas(
                move |bounds, window, cx| {
                    let mask = window.content_mask().bounds.intersect(&bounds);
                    let range = if mask.size.width <= px(0.0)
                        || mask.size.height <= px(0.0)
                        || entries.is_empty()
                    {
                        0..0
                    } else {
                        let mask_top = f32::from(mask.top() - bounds.top()) / s;
                        let mask_bottom = f32::from(mask.bottom() - bounds.top()) / s;
                        let first = tops
                            .partition_point(|top| *top <= mask_top)
                            .saturating_sub(1);
                        let end = tops.partition_point(|top| *top < mask_bottom);
                        first..end
                    };
                    let mut built: Vec<(usize, AnyElement)> = chat
                        .update(cx, |this, cx| {
                            if this.question_list.auto_more.get()
                                && remaining > 0
                                && this.question_list.auto_asked_at.get() != Some(remaining)
                                && this.question_list_at_bottom()
                            {
                                // Scrolled to the bottom after a Show more: the next page comes by itself.
                                this.question_list.auto_asked_at.set(Some(remaining));
                                cx.spawn(async move |this, cx| {
                                    let _ = this.update(cx, |this, cx| {
                                        this.invoke(json!({"type": "questionListMore"}), cx)
                                    });
                                })
                                .detach();
                            }
                            let Some(sections) = snapshot["openQuestions"]["sections"].as_array()
                            else {
                                return Vec::new();
                            };
                            let now_ms = crate::app::gx_chat::now_millis();
                            let mut out = Vec::with_capacity(range.len());
                            for index in range {
                                let element = match entries[index] {
                                    QuestionListEntry::SectionHeader {
                                        section_idx,
                                        folded,
                                    } => sections.get(section_idx).map(|section| {
                                        this.question_section_header(
                                            section,
                                            folded,
                                            &appearance,
                                            cx,
                                        )
                                    }),
                                    QuestionListEntry::Row {
                                        section_idx,
                                        row_idx,
                                        headed,
                                    } => sections
                                        .get(section_idx)
                                        .and_then(|section| section["rows"].as_array())
                                        .and_then(|rows| rows.get(row_idx))
                                        .map(|row| {
                                            this.question_list_row(
                                                headed,
                                                row,
                                                now_ms,
                                                &appearance,
                                                cx,
                                            )
                                        }),
                                    QuestionListEntry::ShowMore { section_idx, total } => {
                                        sections.get(section_idx).map(|section| {
                                            let id = text(section, "id");
                                            this.question_show_more_row(&id, total, &appearance, cx)
                                        })
                                    }
                                };
                                if let Some(element) = element {
                                    out.push((index, element));
                                }
                            }
                            out
                        })
                        .unwrap_or_default();
                    for (index, row) in &mut built {
                        row.layout_as_root(
                            gpui::size(
                                gpui::AvailableSpace::Definite(bounds.size.width),
                                gpui::AvailableSpace::Definite(px(heights[*index] * s)),
                            ),
                            window,
                            cx,
                        );
                        row.prepaint_at(
                            bounds.origin + gpui::point(px(0.0), px(tops[*index] * s)),
                            window,
                            cx,
                        );
                    }
                    built
                },
                |_, rows, window, cx| {
                    for (_, mut row) in rows {
                        row.paint(window, cx);
                    }
                },
            )
            .w_full()
            .h(total_height)
            .flex_shrink_0();
            list = list.child(virtual_rows);
        }
        Some(
            div()
                .id("chat-questions-menu")
                .w_full()
                .child(super::chat_pills::pill_menu_column(
                    "chat-questions",
                    "Chat Resources",
                    header,
                    Some(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px((SEARCH_SPACE - SEARCH_HEIGHT) * s))
                            .child(question_search_field(&input, p).children(clear))
                            .child(list)
                            .into_any_element(),
                    ),
                    None,
                    p,
                ))
                .into_any_element(),
        )
    }

    /// Whether the list is scrolled to its end (and long enough to scroll at all).
    fn question_list_at_bottom(&self) -> bool {
        let scroll = &self.question_list.scroll;
        let max = scroll.max_offset().y;
        max > px(0.0) && scroll.offset().y <= -(max - px(2.0))
    }

    /// The group's last row while the core left rows out (the newest 30 show first): "Show all N"
    /// loads the rest (CDXC:SessionChat 2026-11-10 DECISION: User, of a chat with 867 resources: a
    /// smaller number first, then one quiet row for the rest).
    fn question_show_more_row(
        &self,
        group: &str,
        total: u64,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .id(SharedString::from(format!(
                "chat-questions-show-more:{group}"
            )))
            .role(gpui::Role::Button)
            .aria_label(format!("Show all {total}"))
            .flex_shrink_0()
            .h(px(ROW_HEIGHT * s))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0 * s))
            .rounded(px(5.0 * s))
            .text_size(px(13.0 * s))
            .text_color(p.card_muted)
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.06))
                    .text_color(p.foreground)
            })
            .child(format!("Show all {total}"))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.question_list.auto_more.set(true);
                this.question_list.auto_asked_at.set(None);
                this.invoke(json!({"type": "questionListMore"}), cx);
            }))
            .into_any_element()
    }

    /// A section's header: the chevron, its title and its count, folding the section on a click.
    fn question_section_header(
        &self,
        section: &Value,
        folded: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let id = text(section, "id");
        let title = text(section, "title");
        let count = section["count"].as_u64().unwrap_or(0);
        let toggled = id.clone();
        div()
            .id(SharedString::from(format!("chat-questions-section:{id}")))
            .role(gpui::Role::Button)
            .aria_label(format!("{title} {count}"))
            .aria_expanded(!folded)
            .flex_shrink_0()
            .h(px(SECTION_HEIGHT * s))
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .px(px(4.0 * s))
            .text_size(px(13.0 * s))
            .text_color(p.card_muted)
            .chat_cursor_pointer()
            .hover(|style| style.text_color(p.foreground))
            .child(
                svg()
                    .path(if folded {
                        "titlebar/chevron-right.svg"
                    } else {
                        "titlebar/chevron-down.svg"
                    })
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(p.card_muted),
            )
            .child(title)
            .child(count.to_string())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_question_section(toggled.clone(), cx)
            }))
            .into_any_element()
    }

    /// One form or page: what it is, its title and when it was asked (its tags are only in the
    /// hover tooltip). A click scrolls the transcript to its card and flashes it.
    /// A row's small icon button (shown while the pointer is on the row) that opens the
    /// Snooze lengths (no `action`), or runs `action`. Its press stops here, so it never also jumps to the question.
    #[allow(clippy::too_many_arguments)]
    fn later_row_button(
        &self,
        id: &str,
        label: &'static str,
        action: Option<Value>,
        group: SharedString,
        icon: &'static str,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let row = id.to_string();
        div()
            .id(SharedString::from(format!(
                "chat-questions-later:{id}:{label}"
            )))
            .role(gpui::Role::Button)
            .aria_label(label)
            .flex_shrink_0()
            .size(px(BUTTON_SIZE * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0 * s))
            .opacity(0.0)
            .group_hover(group, |this| this.opacity(1.0))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.1)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(label).build(window, cx)
            })
            .child(svg().path(icon).size(px(13.0 * s)).text_color(p.card_muted))
            .on_click(
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    match &action {
                        Some(action) => this.invoke(action.clone(), cx),
                        None => {
                            let rows = super::option_menu::question_snooze_rows(&row);
                            this.open_button_menu(rows, event, window, cx);
                        }
                    }
                }),
            )
            .into_any_element()
    }

    /// A row's right end: "Snoozed" (a snoozed row) and its age, right-aligned like every row's.
    /// While the pointer is on the row its buttons take that spot instead, so nothing is reserved
    /// for them at rest.
    #[allow(clippy::too_many_arguments)]
    fn row_trailing(
        &self,
        id: &str,
        status: &str,
        starred: bool,
        last_opened: bool,
        age: &str,
        buttons: Vec<(&'static str, Option<Value>, &'static str)>,
        group: SharedString,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let n = buttons.len();
        let slot = if n == 0 {
            0.0
        } else {
            n as f32 * BUTTON_SIZE + (n - 1) as f32 * BUTTON_GAP
        };
        let hide_for_buttons = n > 0;
        let word = if status == "later" {
            Some(self.snoozed_word(id))
        } else {
            status_label(status).map(str::to_string)
        };
        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.0 * s))
            .min_w(px(slot * s))
            .h_full()
            .when(last_opened, |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .when(hide_for_buttons, |this| {
                            this.group_hover(group.clone(), |style| style.opacity(0.0))
                        })
                        .child("Last opened"),
                )
            })
            .when_some(word, |this, label| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .when(hide_for_buttons, |this| {
                            this.group_hover(group.clone(), |style| style.opacity(0.0))
                        })
                        .child(label),
                )
            })
            // A starred page's star (gx-chat-core questions/later.rs `starred_page_ids`).
            .when(starred, |this| {
                this.child(
                    svg()
                        .path("titlebar/star-filled.svg")
                        .size(px(12.0 * s))
                        .flex_shrink_0()
                        .text_color(gpui::Hsla::from(gpui::rgb(super::page_card::STAR_YELLOW)))
                        .when(hide_for_buttons, |this| {
                            this.group_hover(group.clone(), |style| style.opacity(0.0))
                        }),
                )
            })
            .when(!age.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.muted)
                        .font_features(FontFeatures(vec![("tnum".into(), 1)].into()))
                        .when(hide_for_buttons, |this| {
                            this.group_hover(group.clone(), |style| style.opacity(0.0))
                        })
                        .child(age.to_string()),
                )
            })
            .when(n > 0, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .flex()
                        .items_center()
                        .gap(px(BUTTON_GAP * s))
                        .children(buttons.into_iter().map(|(label, action, icon)| {
                            self.later_row_button(id, label, action, group.clone(), icon, p, cx)
                        })),
                )
            })
            .into_any_element()
    }

    fn question_list_row(
        &self,
        headed: bool,
        row: &Value,
        now_ms: i64,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let id = text(row, "id");
        let title = text(row, "title");
        let age = row_age(row, now_ms);
        let kind = text(row, "kind");
        let status = text(row, "status");
        let starred = row["starred"] == true;
        let last_opened = self.snapshot["openQuestions"]["lastOpened"] == row["id"];
        let mut buttons: Vec<(&'static str, Option<Value>, &'static str)> = Vec::new();
        // A page stars from its row (gx-chat-core questions/later.rs `starred_page_ids`).
        if kind == "page" {
            let (label, icon) = if starred {
                ("Unstar page", "titlebar/star-filled.svg")
            } else {
                ("Star page", "titlebar/star.svg")
            };
            buttons.push((
                label,
                Some(json!({"type": "pageStar", "id": id, "starred": !starred})),
                icon,
            ));
        }
        if let Some((label, action)) = later_action(&status, &kind, &id) {
            buttons.push((label, action, later_icon(&status)));
        }
        if let Some((label, action)) = remove_action(&status, &kind, &id) {
            buttons.push((label, Some(action), "titlebar/x.svg"));
        }
        let icon = kind_icon(&kind);
        let group = SharedString::from(format!("chat-questions-row-group:{id}"));
        // Answered forms and pages are green, and so are pages marked Seen (gx-chat-core
        // `SEEN_STATUS`); withdrawn ones dimmed; the rest are the usual grey.
        let (icon_color, title_color) = match status.as_str() {
            "answered" | "seen" => (p.success(), p.foreground),
            "withdrawn" | "canceled" => (p.muted.opacity(0.6), p.card_muted),
            _ => (p.card_muted, p.foreground),
        };
        let tooltip = row_tooltip(row);
        let thread = text(row, "thread");
        let jump = id.clone();
        div()
            .id(SharedString::from(format!("chat-questions-row:{id}")))
            .group(group.clone())
            .role(gpui::Role::Button)
            .aria_label(format!("Go to {title}"))
            .flex()
            .items_center()
            .gap(px(8.0 * s))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(ROW_HEIGHT * s))
            .pl(px(if headed { 20.0 } else { 6.0 } * s))
            .pr(px(4.0 * s))
            .rounded(px(5.0 * s))
            .text_size(px(13.0 * s))
            .chat_cursor_pointer()
            .when(last_opened, |row| row.bg(p.foreground.opacity(0.08)))
            .hover(|style| style.bg(p.foreground.opacity(0.06)))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
            })
            .child(
                svg()
                    .path(icon)
                    .size(px(13.0 * s))
                    .flex_shrink_0()
                    .text_color(icon_color),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(title_color)
                    .child(title),
            )
            // A page a thread posted names the thread.
            .when(!thread.is_empty(), |this| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(140.0 * s))
                        .truncate()
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .child(thread),
                )
            })
            .child(self.row_trailing(
                &id,
                &status,
                starred,
                last_opened,
                &age,
                buttons,
                group,
                p,
                cx,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                // Both open it where it is; the core marks it as the list's last opened one, and
                // gives a page its Previous and Next (`open_from_list`).
                *this.question_list.opened_seen.borrow_mut() = Some(jump.clone());
                this.invoke(
                    json!({"type": "jumpToQuestion", "id": jump, "list": true}),
                    cx,
                );
                this.keep_question_list_open(cx);
            }))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_has_the_title_and_full_time_but_no_q_numbers() {
        let row = json!({
            "title": "Run 4, part 3 of 3",
            "tags": ["Q633", "Q634"],
            "time": "1:57 AM",
            "timeTitle": "1:57 AM, 28th October 2026",
        });
        let tooltip = row_tooltip(&row);
        assert_eq!(tooltip, "Run 4, part 3 of 3\n1:57 AM, 28th October 2026");
        assert!(!tooltip.contains("Q633"));
    }

    #[test]
    fn a_threads_page_tooltip_names_its_thread() {
        let row =
            json!({"title": "Layout notes", "thread": "Fix the sidebar", "timeTitle": "1:57 AM"});
        assert_eq!(
            row_tooltip(&row),
            "Layout notes\nPosted by Fix the sidebar\n1:57 AM"
        );
    }

    #[test]
    fn tooltip_skips_empty_parts() {
        let row = json!({"title": "Page", "tags": [], "time": "", "timeTitle": ""});
        assert_eq!(row_tooltip(&row), "Page");
    }

    #[test]
    fn the_age_is_worded_from_the_stamp_as_the_clock_moves() {
        let row = json!({"atMs": 1_000_000, "age": "stale", "time": "1:57 AM"});
        assert_eq!(row_age(&row, 1_000_000 + 30_000), "now");
        assert_eq!(row_age(&row, 1_000_000 + 4 * 60_000), "4m");
        assert_eq!(row_age(&row, 1_000_000 + 2 * 3_600_000), "2h");
        assert_eq!(row_age(&row, 1_000_000 + 30 * 3_600_000), "1d");
        assert_eq!(row_age(&row, 1_000_000 + 3 * 86_400_000), "3d");
        let unstamped = json!({"age": "5m"});
        assert_eq!(row_age(&unstamped, 9_999_999_999), "5m");
        assert_eq!(row_age(&json!({}), 5), "");
    }

    #[test]
    fn the_snooze_button_toggles_by_section() {
        let (label, action) = later_action("waiting", "form", "f1").unwrap();
        assert_eq!((label, action), ("Snooze", None));
        let (label, action) = later_action("later", "page", "p1").unwrap();
        assert_eq!(label, "Bring back");
        assert_eq!(
            action,
            Some(json!({"type": "questionForLater", "id": "p1", "later": false}))
        );
        for status in ["answered", "withdrawn", "other"] {
            assert!(later_action(status, "form", "x").is_none(), "{status}");
        }
        assert!(later_action("waiting", "chart", "c").is_none());
        assert_eq!(later_icon("later"), "titlebar/arrow-back-up.svg");
        assert_eq!(later_icon("waiting"), "titlebar/clock.svg");
    }

    #[test]
    fn canceled_rows_are_labelled_and_a_canceled_row_has_no_buttons() {
        assert_eq!(status_label("canceled"), Some("Canceled"));
        for status in ["waiting", "answered", "withdrawn", "other"] {
            assert_eq!(status_label(status), None, "{status}");
        }
        assert!(later_action("canceled", "form", "f").is_none());
        assert!(remove_action("canceled", "form", "f").is_none());
    }

    #[test]
    fn only_a_snoozed_row_offers_remove() {
        let (label, action) = remove_action("later", "form", "f1").unwrap();
        assert_eq!(label, "Remove without answering");
        assert_eq!(action, json!({"type": "questionRemove", "id": "f1"}));
        for status in ["waiting", "answered", "withdrawn", "other"] {
            assert!(remove_action(status, "form", "x").is_none(), "{status}");
        }
        assert!(remove_action("later", "chart", "c").is_none());
    }

    #[test]
    fn a_groups_show_more_row_counts_in_its_height_only_while_it_is_open() {
        let whole = json!({"id": "pages", "title": "Pages", "rows": [{"id": "a"}], "count": 30, "remaining": 0});
        let cut = json!({"id": "pages", "title": "Pages", "rows": [{"id": "a"}], "count": 30, "remaining": 29});
        let other = json!({"id": "unanswered", "title": "Unanswered", "rows": [{"id": "w"}], "count": 1, "remaining": 0});
        let mut list = QuestionList::default();
        let plain = json!({"total": 31, "sections": [whole, other.clone()]});
        let with_more = json!({"total": 31, "sections": [cut.clone(), other]});
        let base = questions_menu_height(&plain, &list).unwrap();
        assert_eq!(
            questions_menu_height(&with_more, &list).unwrap(),
            base + ROW_HEIGHT
        );
        // Folded: the group's rows and its Show more both go (the 401 under another group).
        list.toggled.insert("pages".to_string());
        let folded = questions_menu_height(&with_more, &list).unwrap();
        let folded_plain = questions_menu_height(&plain, &list).unwrap();
        assert_eq!(folded, folded_plain, "a folded group shows no Show more");
        // A long page is capped at the list's maximum, Show more row or not.
        let rows: Vec<Value> = (0..15).map(|i| json!({"id": i})).collect();
        let long = json!({"total": 90, "sections": [{"id": "answered", "rows": rows, "count": 80, "remaining": 65}]});
        let capped = questions_menu_height(&long, &list).unwrap();
        assert_eq!(
            capped,
            super::super::chat_pills::MENU_HEADER_HEIGHT
                + super::super::chat_pills::MENU_SECTION_GAP
                + SEARCH_SPACE
                + LIST_MAX
        );
        // Searching keeps the height the list had, so the field does not move while typing.
        let mut found = other_rows(1);
        found["query"] = json!("release");
        assert_eq!(questions_menu_height(&found, &list).unwrap(), capped);
        let mut nothing = json!({"total": 90, "sections": []});
        nothing["query"] = json!("zzz");
        assert_eq!(questions_menu_height(&nothing, &list).unwrap(), capped);
        // Cleared: the list's own height again.
        assert!(questions_menu_height(&other_rows(1), &list).unwrap() < capped);
    }

    fn other_rows(count: usize) -> Value {
        let rows: Vec<Value> = (0..count).map(|i| json!({"id": i})).collect();
        json!({"total": 90, "sections": [{"id": "answered", "rows": rows, "count": count, "remaining": 0}]})
    }

    #[test]
    fn a_group_without_a_title_has_no_header_line() {
        let list = QuestionList::default();
        let row = json!({"id": "a"});
        let headed = json!({"total": 1, "remaining": 0,
            "sections": [{"id": "earlier", "title": "Earlier", "rows": [row.clone()], "count": 1}]});
        let bare = json!({"total": 1, "remaining": 0,
            "sections": [{"id": "earlier", "title": "", "rows": [row], "count": 1}]});
        assert_eq!(
            questions_menu_height(&headed, &list).unwrap()
                - questions_menu_height(&bare, &list).unwrap(),
            SECTION_HEIGHT
        );
    }
}
