//! The bar under an item, the same four seats for all of them: Snooze, Reply, Open or
//! Dismiss, and Seen or Skip, with Seen or Merge for a page for review at its end (page_bar.rs). And
//! the last thing done with its Undo, at the bottom of the list.
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User, of a Live page in Catch up: "maximise the height of the embedded live pages ... we can do something about one below", then on the page "Catch up: more height for the page" picked writing a reply "in the row" (Q3484). So there is one slim row under every item, and the reply box takes the row's place and grows up from it. "Submit joins the row", picked there too (Q3483), was superseded on 2026-12-30: the page's own Send stands in the page's bottom right corner, right above this row (server/src/visual_pages/kit/send_bar.js).

use ghostex_gx_chat_core::extras::suggestion_queue::in_card_order;
use ghostex_gx_core::{InboxMark, InboxRun, InboxRunPhase, InboxRunStep, InboxStepId};
use ghostex_gx_protocol::suggestion_types;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, IntoElement as _, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};

use super::ReplyBox;
use super::page_bar::OWN_ROOM;
use super::parts::{Look, RunButton, key_cap, key_of};
use crate::app::gx_store::InboxWrite;
use crate::app::helpers::floating_glass_active;
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_chat::seats::{SEATS_GAP, SeatSizes, WORDS_FROM, seat_sizes};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::menus::snooze_menu;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{ROW_TEXT, at};
use crate::app::native_inbox::rows::{review_press, text};
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalFieldSkin, ModalPalette, hsla, modal_text_area_skinned,
};
use crate::app::window::toast::{
    StandingUndo, TOAST_CARD_HEIGHT, UndoClock, standing_toast, standing_toast_corner,
};

const REPLY_ROWS: usize = 7;
/// What the bar keeps free at its sides.
const BAR_EDGE: f32 = 11.0;
/// The bar's buttons' distance from the item over them, and from the page's bottom.
const BAR_TOP: f32 = 5.0;
const BAR_FOOT: f32 = 6.0;
pub(super) const BAR_BUTTON: f32 = 30.0;
/// The bar with the line over it.
pub(super) const BAR_HEIGHT: f32 = BAR_TOP + BAR_BUTTON + BAR_FOOT + 1.0;
/// Seats narrower than this can't be read beside Seen or Merge, which then stands over the row.
const SEAT_LEAST: f32 = 56.0;
/// The last thing done's distance from the page's bottom.
pub(super) const NOTICE_FOOT: f32 = 14.0;
/// The empty edge under the answers, and under a secret's field. The bar adds its own gap.
pub(super) const ANSWERS_FOOT: f32 = 6.0;
/// What the last thing done keeps free at its sides: it is as wide as the list's rows, and stands
/// where a card's words do over a card.
const NOTICE_SIDE: f32 = 8.0;
const CARD_EDGE: f32 = 24.0;
/// How wide the page is at least when its top row also says what was done.
const NOTICE_WORDS_FROM: f32 = 360.0;

/// Where the newest thing done is said, with its Undo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticePlace {
    /// At the bottom of the list, over its rows.
    List,
    /// Over the bottom left of the card, without a list and only while it can be taken back.
    Card,
    /// On the page's top row (`run_low_notice`).
    Top,
}

/// `lined` where nothing over it has a line of its own.
fn run_bar(lined: bool, p: &ModalPalette) -> gpui::Div {
    h_flex()
        .flex_shrink_0()
        .w_full()
        .min_h(at(BAR_HEIGHT))
        .px(at(BAR_EDGE))
        .pt(at(BAR_TOP))
        .pb(at(BAR_FOOT))
        .border_t_1()
        .border_color(match lined {
            true => hsla(p.hairline),
            false => gpui::transparent_black(),
        })
}

/// The four seats in the middle of the row.
fn run_seats() -> gpui::Div {
    h_flex()
        .flex_1()
        .min_w_0()
        .justify_center()
        .gap(at(SEATS_GAP))
}

/// One of the bar's four places, as wide on every item.
struct RunSeat {
    button: RunButton,
    sizes: SeatSizes,
    width: f32,
    /// Several words, which take the seat's whole room.
    words: bool,
}

impl RunSeat {
    fn new(label: &'static str, sizes: SeatSizes) -> Self {
        Self {
            button: RunButton::new(label),
            sizes,
            width: sizes.seat,
            words: false,
        }
    }

    fn words(mut self) -> Self {
        self.words = true;
        self
    }

    /// The seat that goes on, with what it is mostly for.
    fn last(mut self) -> Self {
        self.width = self.sizes.last;
        self.button = self.button.look(Look::Primary).key(key_of("catchUpRead"));
        self
    }

    fn icon(mut self, icon: &'static str) -> Self {
        if self.sizes.roomy {
            self.button = self.button.icon(icon);
        }
        self
    }

    fn only(mut self, icon: &'static str) -> Self {
        self.button = self.button.only(icon);
        self
    }

    fn key(mut self, key: impl Into<String>) -> Self {
        self.button = self.button.key(key);
        self
    }

    fn menu(mut self) -> Self {
        if self.sizes.roomy {
            self.button = self.button.menu();
        }
        self
    }

    fn look(mut self, look: Look) -> Self {
        self.button = self.button.look(look);
        self
    }

    fn tip(mut self, tip: impl Into<gpui::SharedString>) -> Self {
        self.button = self.button.tip(tip);
        self
    }

    fn seat(self, id: &'static str, p: &ModalPalette) -> gpui::Stateful<gpui::Div> {
        let button = match self.sizes.roomy {
            true => self.button,
            false => self.button.key(""),
        };
        let edge = if self.sizes.roomy && !self.words {
            6.0
        } else {
            3.0
        };
        let small = !self.sizes.roomy || (self.words && self.width < WORDS_FROM);
        button
            .draw(id, p)
            .w(at(self.width))
            .px(at(edge))
            .justify_center()
            .overflow_hidden()
            .when(small, |seat| seat.text_size(at(12.0)))
    }

    fn on(
        self,
        id: &'static str,
        p: &ModalPalette,
        press: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        self.seat(id, p).on_click(press).into_any_element()
    }

    /// The item has nothing for it.
    fn dimmed(self, id: &'static str, p: &ModalPalette) -> AnyElement {
        let label = self.button.label.clone();
        let seat = RunSeat {
            button: self.button.off(),
            ..self
        };
        (seat.seat(id, p))
            .aria_label(label)
            .opacity(0.4)
            .into_any_element()
    }
}

/// Seen, on what is only there to be seen: a finished item, or a page that asks nothing.
pub(super) fn run_seen(row: &Value) -> Option<Value> {
    if row["finished"] == true && review_press(row).is_none() {
        return Some(row["read"].clone());
    }
    let dismiss = &row["dismiss"];
    (text(dismiss, "label") == "Seen" && dismiss["command"].is_object())
        .then(|| dismiss["command"].clone())
}

/// What the bar's Dismiss runs: the item's own, or a suggestion's, which its core lists among its
/// answers.
pub(in crate::app::native_inbox) fn run_dismiss(row: &Value) -> Option<Value> {
    let own = &row["dismiss"];
    if own["command"].is_object() {
        return (text(own, "label") != "Seen").then(|| own["command"].clone());
    }
    (row["answers"].as_array()?.iter())
        .find(|answer| dismisses(row, answer))
        .map(|answer| answer["command"].clone())
}

fn dismisses(row: &Value, answer: &Value) -> bool {
    text(row, "kind") == "suggestion" && answer["command"]["type"] == "markAllInboxRead"
}

/// What a suggestion's Add to Chat puts in the box of its chat; `None` for every other Reply, and
/// for one from a Ghostex before it.
fn run_reply_pill(row: &Value) -> Option<&str> {
    row["reply"]["pill"]
        .as_str()
        .filter(|pill| !pill.is_empty())
}

pub(super) fn run_reply_word(row: &Value) -> &'static str {
    match run_reply_pill(row) {
        Some(_) => ghostex_i18n::tr(suggestion_types::ADD_TO_CHAT),
        None => "Reply",
    }
}

/// The numbered answers above the bar: Seen or Merge for what is for review, and an item's own without
/// what the bar has.
pub(super) fn run_item_answers(row: &Value) -> Vec<Value> {
    if let Some((word, command)) = review_press(row) {
        return vec![json!({
            "label": word,
            "command": command,
            "approves": word == "Merge",
            "sees": word == "Seen",
        })];
    }
    let answers = (row["answers"].as_array().into_iter().flatten())
        .filter(|answer| !dismisses(row, answer))
        .cloned()
        .collect();
    // A press opens the box for the words that go with it.
    let comment = &row["comment"];
    let comment = (comment["command"].is_object())
        .then(|| json!({ "label": comment["label"], "comment": comment }));
    in_card_order(answers, comment)
}

impl InboxPage {
    /// A page's own window lies over everything this one draws and would show a still picture under
    /// a notice, so there the notice never stands on it.
    pub(super) fn run_notice_place(&self, run: &InboxRun) -> NoticePlace {
        let page = self.run_shows_page(run);
        match self.has_run_list() {
            _ if self.run_is_low() || self.look().is_bare() => NoticePlace::Top,
            true => NoticePlace::List,
            false if page => NoticePlace::Top,
            false => NoticePlace::Card,
        }
    }

    /// What the list keeps free under its last row, so that every row can be seen over the notice.
    pub(super) fn run_notice_room(&self, run: &InboxRun) -> Pixels {
        match self.run_is_low() || run.phase == InboxRunPhase::Start {
            true => px(0.0),
            false => px(TOAST_CARD_HEIGHT) + at(NOTICE_FOOT),
        }
    }

    /// The newest thing done, when it stands at `place`: the last child of the list, or of what is
    /// under the card.
    pub(super) fn run_notice(
        &self,
        place: NoticePlace,
        run: &InboxRun,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // On the way out the Inbox's own notice has it (render.rs `render_done`).
        if self.run_notice_place(run) != place || self.run(cx).is_none() {
            return None;
        }
        let done = run.last_done()?;
        let undo = run.undoable().is_some().then(|| {
            let press = cx.listener(|this, _: &(), _, cx| this.undo_run(cx));
            StandingUndo {
                key: Some(key_of("catchUpUndo"))
                    .filter(|key| !key.is_empty())
                    .map(|key| key_cap(&key, p).into_any_element()),
                clock: self.undo_clock(run, cx),
                press: Box::new(move |window, cx| press(&(), window, cx)),
            }
        });
        if place == NoticePlace::Card && undo.is_none() {
            return None;
        }
        let frosted = floating_glass_active(window);
        let toast = standing_toast("inbox-run-undo", &done.what, &done.title, undo, frosted);
        let (side, edge) = (NOTICE_SIDE * chat_scale(), CARD_EDGE * chat_scale());
        Some(match place {
            NoticePlace::Card => div()
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .w_full()
                .child(standing_toast_corner(edge, edge, side, toast))
                .into_any_element(),
            _ => standing_toast_corner(side, side, NOTICE_FOOT * chat_scale(), toast),
        })
    }

    fn undo_clock(&self, run: &InboxRun, cx: &gpui::App) -> Option<UndoClock> {
        self.app.upgrade()?.read(cx).inbox_run_undo_clock(run, cx)
    }

    /// Whether the page's top row says the newest thing done.
    pub(super) fn has_low_notice(&self, run: &InboxRun) -> bool {
        run.last_done().is_some() && self.run_notice_place(run) == NoticePlace::Top
    }

    /// The newest thing done and its Undo, on the page's top row. `roomy`: with its words, which
    /// also stay where there is nothing to undo.
    pub(in crate::app::native_inbox) fn run_low_notice(
        &self,
        run: &InboxRun,
        roomy: bool,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let done = (run.last_done()).filter(|_| self.has_low_notice(run))?;
        let what = masked_string(ghostex_i18n::tr_sent(&done.what).to_string());
        let undo = run.undoable().is_some().then(|| {
            RunButton::new("Undo")
                .clock(self.undo_clock(run, cx))
                .key(key_of("catchUpUndo"))
                .look(Look::Quiet)
                .draw("inbox-run-undo", p)
                .on_click(cx.listener(|this, _, _, cx| this.undo_run(cx)))
        });
        let notice = h_flex()
            .min_w_0()
            .max_w(at(260.0))
            .gap(at(2.0))
            .text_size(at(ROW_TEXT))
            .text_color(hsla(p.muted))
            // Beside the page's title and Stop there is only room for Undo on a narrow page.
            .when(
                undo.is_none() || (roomy && self.page_width() >= NOTICE_WORDS_FROM),
                |row| row.child(div().min_w_0().truncate().child(what)),
            )
            .children(undo);
        Some(notice.into_any_element())
    }

    /// The reply box with its Cancel and Send, while it is open. `slim`: a line as high as a button.
    pub(super) fn run_reply_row(
        &self,
        p: &ModalPalette,
        corners: f32,
        slim: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let reply = self.run_view.reply.as_ref()?;
        let skin = ModalFieldSkin {
            background: p.raised,
            border: p.hairline,
            focus_border: p.muted,
            text_size: ROW_TEXT * chat_scale(),
            radius: corners,
        };
        let (least, over) = if slim {
            (BAR_BUTTON, 4.0)
        } else {
            (44.0, 12.0)
        };
        let (least, over) = (least * chat_scale(), over * chat_scale());
        let field =
            modal_text_area_skinned(p, &reply.input, skin, least, over, false, None, window, cx);
        // Where several answers can be ticked, this is the only Send while the box is open.
        let several = (self.run(cx).and_then(|run| self.run_item(&run)))
            .is_some_and(|(_, row)| row["choices"].as_array().is_some_and(|all| !all.is_empty()));
        let ready =
            !several || !self.run_view.ticks.is_empty() || !self.run_reply_words(cx).is_empty();
        let row = h_flex()
            .w_full()
            .items_end()
            .gap(at(SEATS_GAP))
            .child(div().flex_1().min_w_0().child(field))
            .child(
                RunButton::new("Cancel")
                    .look(Look::Quiet)
                    .draw("inbox-run-reply-cancel", p)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_run_reply(cx);
                        this.take_keyboard(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                RunButton::new(match reply.write {
                    InboxWrite::Comment => suggestion_types::REPLY,
                    _ => "Send",
                })
                .key("\u{21b5}")
                .look(Look::Primary)
                .draw("inbox-run-reply-send", p)
                .when(!ready, |send| send.opacity(0.45))
                .when(ready, |send| {
                    send.on_click(cx.listener(|this, _, _, cx| this.send_run_reply(cx)))
                }),
            );
        Some(row)
    }

    /// The four seats a chat's Catch up has (gx-chat-core inbox_catch_up/seats.rs), of the same
    /// sizes: what the item does not have is an empty place, and nothing moves from one item to the next.
    pub(super) fn render_run_bar(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        gone: bool,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = step.entry.row.clone();
        // A page's card draws its lower line over the bar.
        let bar = run_bar(!row["page"].is_object(), p);
        let corners = crate::app::window::MODAL_RADIUS_CONTROL * chat_scale();
        if let Some(writes) = self.run_reply_row(p, corners, true, window, cx) {
            return bar.child(writes).into_any_element();
        }
        let on = step.id.clone();
        let sizes = self.run_seat_sizes();
        let looking = run.looking();
        let open = !looking && !gone && row["busy"] != true;
        let seat = |label: &'static str| RunSeat::new(label, sizes);
        // What the item has nothing for is an empty place (seats.rs in gx-chat-core has the user's
        // words); what only waits for its answer to go out is dimmed.
        let sending = !looking && !gone && row["busy"] == true;
        let absent = |seat: RunSeat, id: &'static str, has: bool| match sending && has {
            true => seat.dimmed(id, p),
            false => (div().flex_shrink_0().w(at(sizes.seat)).h(at(1.0))).into_any_element(),
        };

        let restores = looking && self.run_restores(run, step.entry, cx).is_ok();
        let (snooze, reply) = (
            open && row["snooze"].is_array(),
            open && super::secret::takes_reply(&row),
        );
        let link = text(&row["link"], "url").to_string();
        let dismiss = run_dismiss(&row).filter(|_| open);
        let seen = run_seen(&row).filter(|_| open);
        let back = |seat: RunSeat, cx: &mut Context<Self>| {
            seat.tip("Go back to where you were").on(
                "inbox-run-back",
                p,
                cx.listener(|this, _, _, cx| this.run_step(cx, InboxRun::look_back)),
            )
        };
        // The first seat: Snooze, or on a done item the way back. Snooze's list also leaves what is
        // only there to be seen (`show_run_snooze`).
        let first = if restores {
            back(seat("Back").key(key_of("catchUpLater")), cx)
        } else if snooze {
            let (on, row) = (on.clone(), row.clone());
            seat("Snooze")
                .menu()
                .tip("Hide it, then bring it back later")
                .seat("inbox-run-snooze", p)
                .on_prepaint(record_menu_owner(&self.run_view.snooze_button))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        let press = press_position(event);
                        this.show_run_snooze(&on, &row, press, window, cx);
                    }),
                )
                .into_any_element()
        } else if seen.is_some() {
            let on = on.clone();
            (seat("Skip").key(key_of("catchUpLater")))
                .tip("Go on. It stays in your Inbox")
                .on(
                    "inbox-run-later",
                    p,
                    cx.listener(move |this, _, _, cx| this.run_later(on.clone(), cx)),
                )
        } else {
            absent(
                seat("Snooze").menu(),
                "inbox-run-snooze",
                row["snooze"].is_array(),
            )
        };
        let reply_seat = match reply {
            true => {
                let (on, row) = (on.clone(), row.clone());
                // Add to Chat takes the seat's whole room: its word stands alone.
                let button = match run_reply_pill(&row) {
                    Some(_) => (seat(run_reply_word(&row)).words()).tip("Reply in the chat box"),
                    None => seat("Reply")
                        .icon("titlebar/arrow-back-up.svg")
                        .key(key_of("catchUpReply")),
                };
                button.on(
                    "inbox-run-reply",
                    p,
                    cx.listener(move |this, _, window, cx| {
                        this.press_run_reply(&on, &row, window, cx)
                    }),
                )
            }
            false => absent(
                seat("Reply").icon("titlebar/arrow-back-up.svg"),
                "inbox-run-reply",
                super::secret::takes_reply(&row),
            ),
        };
        let fourth = if !link.is_empty() {
            seat("Open")
                .tip(text(&row["link"], "label").to_string())
                .on(
                    "inbox-run-fourth",
                    p,
                    cx.listener(move |_, _, _, cx| cx.open_url(&link)),
                )
        } else if let Some(command) = dismiss {
            let on = on.clone();
            seat("Discard")
                .tip("Drop it unanswered. Undo from Recent")
                .on(
                    "inbox-run-fourth",
                    p,
                    cx.listener(move |this, _, _, cx| {
                        let (mark, said) = (InboxMark::NotNeeded, "Discarded".to_string());
                        this.run_answer(on.clone(), mark, said, command.clone(), cx)
                    }),
                )
        } else {
            absent(
                seat("Discard"),
                "inbox-run-fourth",
                run_dismiss(&row).is_some(),
            )
        };
        let next = if restores {
            let key = step.entry.key.clone();
            let (label, hint, _) = Self::run_restore_words(step.entry);
            seat(label).last().tip(hint).on(
                "inbox-run-next",
                p,
                cx.listener(move |this, _, _, cx| this.restore_run_item(key.clone(), cx)),
            )
        } else if looking {
            back(seat("Back").last(), cx)
        } else if row["busy"] == true && !gone {
            seat("Sending\u{2026}")
                .last()
                .key("")
                .dimmed("inbox-run-next", p)
        } else {
            let next = match seen.is_some() {
                true => seat("Seen").last().tip("Mark it seen and go on"),
                false if gone => (seat("Next").last())
                    .only("titlebar/arrow-right.svg")
                    .tip("Go on to the next one"),
                false => (seat("Skip").last())
                    .only("titlebar/arrow-right.svg")
                    .look(Look::Plain)
                    .tip("Go on. It stays in your Inbox"),
            };
            next.on(
                "inbox-run-next",
                p,
                cx.listener(|this, _, _, cx| {
                    if let Some(run) = this.run(cx) {
                        this.run_next(&run, cx);
                    }
                }),
            )
        };
        let own = (row["page"].is_object())
            .then(|| self.row_approve(&on, &row, gone, p, cx))
            .flatten();
        // The seats keep this end free on every item (`run_seat_sizes`).
        let own = own.map(|own| {
            div()
                .absolute()
                .right(at(BAR_EDGE))
                .top(at(BAR_TOP))
                .child(own)
        });
        let seats = run_seats()
            .child(first)
            .child(reply_seat)
            .child(fourth)
            .child(next);
        bar.relative().child(seats).children(own).into_any_element()
    }

    /// The bar of the last card: Done where Seen and Next were, and nothing in the other seats.
    pub(super) fn render_run_end_bar(
        &self,
        key: &'static str,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sizes = self.run_seat_sizes();
        let empty = || div().flex_shrink_0().w(at(sizes.seat)).h(at(1.0));
        let seats = run_seats().children((0..3).map(|_| empty())).child(
            RunSeat::new("Done", sizes)
                .last()
                .key(key)
                .tip("Back to the Inbox")
                .on(
                    "inbox-run-next",
                    p,
                    cx.listener(|this, _, _, cx| {
                        // It came up under a press meant for the item before it.
                        if !this.too_soon() {
                            this.stop_run(cx)
                        }
                    }),
                ),
        );
        run_bar(true, p).child(seats).into_any_element()
    }

    /// The bar's room for its buttons.
    fn run_bar_width(&self) -> f32 {
        let list = match self.has_run_list() {
            true => self.run_list_width(),
            false => 0.0,
        };
        self.page_width() - list - 2.0 * BAR_EDGE
    }

    /// Whether the bar has room for Seen or Merge beside the seats.
    pub(super) fn row_takes_approve(&self) -> bool {
        seat_sizes(self.run_bar_width() - 2.0 * OWN_ROOM).seat >= SEAT_LEAST
    }

    pub(super) fn run_seat_sizes(&self) -> SeatSizes {
        let room = self.run_bar_width();
        seat_sizes(match self.row_takes_approve() {
            true => room - 2.0 * OWN_ROOM,
            false => room,
        })
    }

    pub(super) fn show_run_snooze(
        &self,
        on: &InboxStepId,
        row: &Value,
        press: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InboxStepId(key) = on;
        // The floating card has it in its ⋯.
        let button = match self.run_floats(cx) {
            true => self.run_view.more_button.get(),
            false => self.run_view.snooze_button.get(),
        };
        let Some(button) = button else {
            return;
        };
        let mut rows = snooze_menu(row, key);
        if run_seen(row).is_some() && !self.run_floats(cx) {
            rows.push(serde_json::json!({ "separator": true }));
            rows.push(serde_json::json!({
                "label": "Skip for now",
                "tooltip": "Go on. It stays in your Inbox",
                "command": { "type": "inboxMenu", "op": "skip", "key": key },
            }));
        }
        self.show_menu(
            "inbox-run-snooze".to_string(),
            rows,
            button,
            press,
            window,
            cx,
        );
    }

    pub(super) fn reply_has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        self.run_view.reply.as_ref().is_some_and(|reply| {
            gpui::Focusable::focus_handle(reply.input.read(cx), cx).is_focused(window)
        })
    }

    /// The item's Reply: its box, or for a suggestion's Add to Chat the box of its chat.
    pub(super) fn press_run_reply(
        &mut self,
        on: &InboxStepId,
        row: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pill) = run_reply_pill(row).map(str::to_string) else {
            self.open_run_reply(on, InboxWrite::Reply, window, cx);
            return;
        };
        let on = on.clone();
        self.with_app(cx, move |app, cx| app.inbox_run_add_to_chat(&on, &pill, cx));
    }

    pub(super) fn open_run_reply(
        &mut self,
        on: &InboxStepId,
        write: InboxWrite,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A tick takes the keyboard from an open box: what stands in it stays.
        if let Some(reply) = (self.run_view.reply.as_ref()).filter(|reply| reply.write == write) {
            (reply.input).update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        // The other box may be open with words in it (Reply, then Comment + queue).
        self.close_run_reply(cx);
        let InboxStepId(key) = on;
        let unsent = self.take_unsent_reply(on, write, cx);
        let comment = match write {
            InboxWrite::Comment => (self.run(cx).and_then(|run| self.run_item(&run)))
                .map(|(_, row)| row["comment"].clone()),
            _ => None,
        }
        .unwrap_or_default();
        let words = (self.run_view.drafts.get(&(key.clone(), write)).cloned())
            .or(unsent)
            // What it was queued with before it was taken back.
            .or_else(|| comment["words"].as_str().map(str::to_string))
            .unwrap_or_default();
        let hint = match comment["hint"].as_str() {
            Some(hint) => ghostex_i18n::tr(hint).to_string(),
            None => "Write a reply".to_string(),
        };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, REPLY_ROWS)
                .submit_on_enter(true)
                .placeholder(hint)
                .default_value(words)
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, _, cx| {
                match event {
                    // Shift+Enter starts a new line.
                    InputEvent::PressEnter { shift: false, .. } => this.send_run_reply(cx),
                    // Its Send is dimmed while there is nothing to send.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            },
        );
        super::live_page::reclaim_keyboard(window);
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
        });
        self.run_view.reply = Some(ReplyBox {
            write,
            input,
            _events: events,
        });
        cx.notify();
    }

    /// Puts the reply box away and keeps what was written for its item.
    pub(super) fn close_run_reply(&mut self, cx: &mut Context<Self>) {
        let Some(reply) = self.run_view.reply.take() else {
            return;
        };
        let words = reply.input.read(cx).value().trim().to_string();
        if let Some((_, Some(InboxStepId(key)))) = self.run_view.shown.clone() {
            // A key pasted here by mistake is never kept.
            if words.is_empty() || self.reply_holds_secret(&words, cx) {
                self.run_view.drafts.remove(&(key, reply.write));
            } else {
                self.run_view.drafts.insert((key, reply.write), words);
            }
        }
    }

    /// What is written in the open reply box, "" while there is none.
    pub(super) fn run_reply_words(&self, cx: &gpui::App) -> String {
        (self.run_view.reply.as_ref())
            .map(|reply| reply.input.read(cx).value().trim().to_string())
            .unwrap_or_default()
    }

    fn send_run_reply(&mut self, cx: &mut Context<Self>) {
        let Some(reply) = &self.run_view.reply else {
            return;
        };
        let words = reply.input.read(cx).value().trim().to_string();
        if self.run_view.secret.is_none() {
            self.run_send_reply(cx);
        } else if !words.is_empty() {
            self.reply_to_run_secret(words, cx);
        }
    }
}
