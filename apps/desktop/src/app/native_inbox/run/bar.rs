//! The bar under an item, the same five seats for all of them: Later, Snooze, Reply, Open or
//! Dismiss, and Seen or Next. And the last thing done with its Undo, at the bottom of the list.

use ghostex_gx_chat_core::extras::inbox_hints;
use ghostex_gx_core::{InboxMark, InboxRun, InboxRunPhase, InboxRunStep, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, IntoElement as _, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, Window, div, px, relative,
};
use gpui_component::input::{InputEvent, TextareaState};
use gpui_component::{ElementExt as _, h_flex};
use serde_json::{Value, json};

use super::ReplyBox;
use super::parts::{Look, RunButton, key_cap, key_of};
use crate::app::helpers::floating_glass_active;
use crate::app::native_chat::card_deck::{CARD_WIDTH, CardDeck as _};
use crate::app::native_chat::seats::{SEATS_GAP, SeatSizes, seat_sizes};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::menus::snooze_menu;
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{ROW_TEXT, at};
use crate::app::native_inbox::rows::text;
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{
    ModalFieldSkin, ModalPalette, hsla, modal_text_area_skinned,
};
use crate::app::window::toast::{
    StandingUndo, TOAST_CARD_HEIGHT, standing_toast, standing_toast_corner,
};

const REPLY_ROWS: usize = 7;
/// What the bar keeps free at its sides.
const BAR_EDGE: f32 = 24.0;
/// The bar's buttons' distance from the item over them, and from the page's bottom.
const BAR_GAP: f32 = 12.0;
pub(super) const BAR_FOOT: f32 = 14.0;
const BAR_BUTTON: f32 = 34.0;
/// What the last thing done keeps free at its sides: it is as wide as the list's rows.
const NOTICE_SIDE: f32 = 8.0;
/// How wide the page is at least when its top row also says what was done.
const NOTICE_WORDS_FROM: f32 = 360.0;

/// Where the newest thing done is said, with its Undo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticePlace {
    /// At the bottom of the list, over its rows.
    List,
    /// Where the list would be, on the bar's line: a page has the list's room.
    BesideBar,
    /// Over the bottom left of the card, without a list and only while it can be taken back.
    Card,
    /// On the page's top row (`run_low_notice`).
    Top,
}

/// `gap` is over its buttons.
fn run_bar(gap: f32) -> gpui::Div {
    h_flex()
        .flex_shrink_0()
        .w_full()
        .max_w(at(CARD_WIDTH + 48.0))
        .mx_auto()
        .min_h(at(gap + BAR_BUTTON + BAR_FOOT))
        .justify_center()
        .px(at(BAR_EDGE))
        .pt(at(gap))
        .pb(at(BAR_FOOT))
        .gap(at(SEATS_GAP))
}

/// One of the bar's five places, as wide on every item.
struct RunSeat {
    button: RunButton,
    sizes: SeatSizes,
    width: f32,
}

impl RunSeat {
    fn new(label: &'static str, sizes: SeatSizes) -> Self {
        Self {
            button: RunButton::new(label),
            sizes,
            width: sizes.seat,
        }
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
        let edge = if self.sizes.roomy { 6.0 } else { 3.0 };
        button
            .draw(id, p)
            .w(at(self.width))
            .px(at(edge))
            .justify_center()
            .overflow_hidden()
            .when(!self.sizes.roomy, |seat| seat.text_size(at(12.0)))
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
    let approves = row["review"]["approve"]["command"].is_object();
    if row["finished"] == true && !approves {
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

/// The numbered answers above the bar: Approve for what is for review, and an item's own without
/// what the bar has.
pub(super) fn run_item_answers(row: &Value) -> Vec<Value> {
    let approve = &row["review"]["approve"]["command"];
    if approve.is_object() {
        return vec![json!({ "label": "Approve", "command": approve, "approves": true })];
    }
    (row["answers"].as_array().into_iter().flatten())
        .filter(|answer| !dismisses(row, answer))
        .cloned()
        .collect()
}

impl InboxPage {
    /// A page's own window lies over everything this one draws and would show a still picture under
    /// a notice, so there the notice never stands on it.
    pub(super) fn run_notice_place(&self, run: &InboxRun) -> NoticePlace {
        let page = run.phase == InboxRunPhase::Item
            && (run.step()).is_some_and(|step| step.entry.row["page"].is_object());
        match self.has_run_list() {
            _ if self.run_is_low() => NoticePlace::Top,
            true if self.look().list_share() > 0.0 => NoticePlace::List,
            true => NoticePlace::BesideBar,
            false if page => NoticePlace::Top,
            false => NoticePlace::Card,
        }
    }

    /// What the list keeps free under its last row, so that every row can be seen over the notice.
    pub(super) fn run_notice_room(&self, run: &InboxRun) -> Pixels {
        match self.run_is_low() || run.phase == InboxRunPhase::Start {
            true => px(0.0),
            false => px(TOAST_CARD_HEIGHT) + at(BAR_FOOT),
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
                press: Box::new(move |window, cx| press(&(), window, cx)),
            }
        });
        if place == NoticePlace::Card && undo.is_none() {
            return None;
        }
        let title = match place {
            // As low as the bar's line.
            NoticePlace::BesideBar => "",
            _ => done.title.as_str(),
        };
        let frosted = floating_glass_active(window);
        let toast = standing_toast("inbox-run-undo", &done.what, title, undo, frosted);
        let (side, edge) = (NOTICE_SIDE * chat_scale(), BAR_EDGE * chat_scale());
        Some(match place {
            NoticePlace::BesideBar => h_flex()
                .absolute()
                .left_0()
                .bottom(at(BAR_FOOT))
                .w(at(self.run_list_width()))
                .h(at(BAR_BUTTON))
                .px(px(side))
                .child(toast)
                .into_any_element(),
            NoticePlace::Card => div()
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .w_full()
                .child(standing_toast_corner(edge, edge, side, toast))
                .into_any_element(),
            _ => standing_toast_corner(side, side, BAR_FOOT * chat_scale(), toast),
        })
    }

    /// The newest thing done and its Undo, on the page's top row.
    pub(in crate::app::native_inbox) fn run_low_notice(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let done = (run.last_done()).filter(|_| self.run_notice_place(run) == NoticePlace::Top)?;
        let what = masked_string(ghostex_i18n::tr_sent(&done.what).to_string());
        let undo = run.undoable().is_some().then(|| {
            RunButton::new("Undo")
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
                undo.is_none() || self.page_width() >= NOTICE_WORDS_FROM,
                |row| row.child(div().min_w_0().truncate().child(what)),
            )
            .children(undo);
        Some(notice.into_any_element())
    }

    /// The five seats a chat's Catch up has (gx-chat-core inbox_catch_up/seats.rs), of the same
    /// sizes: what the item does not have is dimmed, and nothing moves from one item to the next.
    pub(super) fn render_run_bar(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        gone: bool,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let floats = self.run_floats(cx);
        let gap = self.run_bar_gap(floats);
        if let Some(reply) = self.run_view.reply.as_ref() {
            return run_bar(gap)
                .items_end()
                .child(div().flex_1().min_w_0().child(modal_text_area_skinned(
                    p,
                    &reply.input,
                    ModalFieldSkin {
                        background: p.raised,
                        border: p.hairline,
                        focus_border: p.muted,
                        text_size: ROW_TEXT * chat_scale(),
                    },
                    44.0 * chat_scale(),
                    false,
                    None,
                    window,
                    cx,
                )))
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
                    RunButton::new("Send")
                        .key("\u{21b5}")
                        .look(Look::Primary)
                        .draw("inbox-run-reply-send", p)
                        .on_click(cx.listener(|this, _, _, cx| this.send_run_reply(cx))),
                )
                .into_any_element();
        }
        let row = step.entry.row.clone();
        let on = step.id.clone();
        let sizes = self.run_seat_sizes();
        let looking = run.looking();
        let open = !looking && !gone && row["busy"] != true;
        let seat = |label: &'static str| RunSeat::new(label, sizes);

        let restores = looking && self.run_restores(run, step.entry, cx).is_ok();
        let (snooze, reply) = (
            open && row["snooze"].is_array(),
            open && super::secret::takes_reply(&row),
        );
        let link = text(&row["link"], "url").to_string();
        let dismiss = run_dismiss(&row).filter(|_| open);
        let seen = run_seen(&row).filter(|_| open);
        // Nothing to go on to from a notice that floats alone, and maybe nothing else to do with it.
        let alone = floats && open;
        if alone && !snooze && !reply && seen.is_none() && link.is_empty() && dismiss.is_none() {
            return div().h(at(8.0)).into_any_element();
        }

        let back = |seat: RunSeat, cx: &mut Context<Self>| {
            seat.tip("Go back to where you were").on(
                "inbox-run-back",
                p,
                cx.listener(|this, _, _, cx| this.run_step(cx, InboxRun::look_back)),
            )
        };
        let later = if restores {
            back(seat("Back").key(key_of("catchUpLater")), cx)
        } else {
            let on = on.clone();
            let later = seat("Later")
                .icon("titlebar/clock.svg")
                .key(key_of("catchUpLater"));
            match open && seen.is_some() {
                true => later.tip("Go on. It stays in your Inbox").on(
                    "inbox-run-later",
                    p,
                    cx.listener(move |this, _, _, cx| this.run_later(on.clone(), cx)),
                ),
                false => later.dimmed("inbox-run-later", p),
            }
        };
        let snooze_seat = match snooze {
            true => {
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
            }
            false => seat("Snooze").menu().dimmed("inbox-run-snooze", p),
        };
        let reply_seat = match reply {
            true => {
                let on = on.clone();
                seat("Reply")
                    .icon("titlebar/arrow-back-up.svg")
                    .key(key_of("catchUpReply"))
                    .on(
                        "inbox-run-reply",
                        p,
                        cx.listener(move |this, _, window, cx| {
                            this.open_run_reply(&on, window, cx)
                        }),
                    )
            }
            false => seat("Reply")
                .icon("titlebar/arrow-back-up.svg")
                .dimmed("inbox-run-reply", p),
        };
        let has_fourth = !link.is_empty() || dismiss.is_some();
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
            seat("Dismiss")
                .tip("Drop it unanswered. Undo from Recent")
                .on(
                    "inbox-run-fourth",
                    p,
                    cx.listener(move |this, _, _, cx| {
                        let (mark, said) = (InboxMark::NotNeeded, "Dismissed".to_string());
                        this.run_answer(on.clone(), mark, said, command.clone(), cx)
                    }),
                )
        } else {
            seat("Open").dimmed("inbox-run-fourth", p)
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
                false if gone => seat("Next").last().tip("Go on to the next one"),
                false => (seat("Next").last())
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
        run_bar(gap)
            .when(!alone, |bar| bar.child(later))
            .when(!alone || snooze, |bar| bar.child(snooze_seat))
            .when(!alone || reply, |bar| bar.child(reply_seat))
            .when(!alone || has_fourth, |bar| bar.child(fourth))
            .when(!alone || seen.is_some(), |bar| bar.child(next))
            .into_any_element()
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
        run_bar(self.run_bar_gap(false))
            .children((0..4).map(|_| empty()))
            .child(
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
            )
            .into_any_element()
    }

    /// The empty edge under the answers, and under a secret's field. The bar adds its own gap.
    pub(super) fn run_answers_foot(&self, cx: &gpui::App) -> f32 {
        if self.run_floats(cx) { 16.0 } else { 6.0 }
    }

    /// A low page has no room to spare, and a notice that floats alone keeps its gap over the bar.
    fn run_bar_gap(&self, floats: bool) -> f32 {
        if floats || self.run_is_low() {
            4.0
        } else {
            BAR_GAP
        }
    }

    fn run_seat_sizes(&self) -> SeatSizes {
        let list = match self.has_run_list() {
            true => self.run_list_width(),
            false => 0.0,
        };
        seat_sizes(self.page_width() - list - 2.0 * BAR_EDGE)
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
        let Some(button) = self.run_view.snooze_button.get() else {
            return;
        };
        self.show_menu(
            "inbox-run-snooze".to_string(),
            snooze_menu(row, key),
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

    pub(super) fn open_run_reply(
        &mut self,
        on: &InboxStepId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InboxStepId(key) = on;
        let unsent = (self.app.upgrade())
            .and_then(|app| app.update(cx, |app, _| app.take_unsent_inbox_words(on)));
        let words = (self.run_view.drafts.get(key).cloned())
            .or(unsent)
            .unwrap_or_default();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, REPLY_ROWS)
                .submit_on_enter(true)
                .placeholder("Write a reply")
                .default_value(words)
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |this: &mut Self, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.send_run_reply(cx);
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
                self.run_view.drafts.remove(&key);
            } else {
                self.run_view.drafts.insert(key, words);
            }
        }
    }

    fn send_run_reply(&mut self, cx: &mut Context<Self>) {
        let Some(reply) = &self.run_view.reply else {
            return;
        };
        let words = reply.input.read(cx).value().trim().to_string();
        if words.is_empty() {
            return;
        }
        if self.run_view.secret.is_some() {
            self.reply_to_run_secret(words, cx);
        } else {
            self.run_send_reply(("text", json!(words)), cx);
        }
    }
}
