//! Catch up on the Inbox page: the list stays at the left and each item opens beside it, from a
//! start that says how much there is to an end that says what was done. gx-core `inbox_run.rs` has
//! the rules and the decision, gx_store/inbox/run.rs keeps the run; this folder draws it: the list
//! (list.rs), the start and the end (ends.rs), an item (item.rs) with its bar (bar.rs), and the
//! Live page in it (live_page.rs, live_page_web.rs).

mod bar;
mod deck;
mod ends;
mod item;
mod list;
#[cfg(not(ghostex_web))]
#[path = "live_page.rs"]
mod live_page;
#[cfg(ghostex_web)]
#[path = "live_page_web.rs"]
mod live_page;
mod parts;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use ghostex_gx_core::{InboxMark, InboxPart, InboxRun, InboxRunPhase, InboxStepId};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Entity, IntoElement as _, KeyDownEvent, ParentElement as _, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, relative,
};
use gpui_component::input::TextareaState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use web_time::{Duration, Instant};

use super::page::InboxPage;
use super::parts::at;
use super::rows::text;
use crate::app::gx_store::InboxWrite;
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_chat::keyboard::matches_configured_inbox_hotkey as bound;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_sidebar::menus::MenuOwner;
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

/// The list beside an item, and on a page narrower than `NARROW`.
const LIST_WIDTH: f32 = 336.0;
const LIST_WIDTH_NARROW: f32 = 290.0;
const NARROW: f32 = 920.0;
/// A page narrower than this has no room for a list beside the item.
const NO_LIST: f32 = 640.0;
/// How long an item is on screen before it can be answered, so a second press meant for the one
/// before never answers it.
const SETTLE: Duration = Duration::from_millis(250);
const ANSWER_KEYS: [&str; 4] = [
    "catchUpAnswer1",
    "catchUpAnswer2",
    "catchUpAnswer3",
    "catchUpAnswer4",
];

pub(in crate::app::native_inbox) struct ReplyBox {
    input: Entity<TextareaState>,
    _events: Subscription,
}

/// What the page itself keeps of the run it draws.
#[derive(Default)]
pub(in crate::app::native_inbox) struct RunView {
    /// What was drawn beside the list last, and when it came.
    shown: Option<(InboxRunPhase, Option<InboxStepId>)>,
    came: Option<Instant>,
    /// When the run came on screen: its list moves in from the page's whole width.
    began: Option<Instant>,
    reply: Option<ReplyBox>,
    /// The words of a reply that was put aside, by its item.
    drafts: HashMap<String, String>,
    /// The answers ticked where several can be.
    ticks: BTreeSet<usize>,
    snooze_button: MenuOwner,
    more_button: MenuOwner,
    list_scroll: ScrollHandle,
    /// The list still has to be scrolled to the row that is open.
    reveal: Rc<Cell<bool>>,
    live: live_page::LivePage,
}

impl InboxPage {
    pub(super) fn run(&self, cx: &gpui::App) -> Option<Rc<InboxRun>> {
        self.app.upgrade()?.read(cx).inbox_run()
    }

    /// The page's width in lengths of its own (`at`): larger text leaves it less room.
    pub(super) fn page_width(&self) -> f32 {
        self.page_bounds.get().map_or(f32::MAX, |bounds| {
            f32::from(bounds.size.width) / chat_scale()
        })
    }

    fn is_narrow(&self) -> bool {
        self.page_width() < NARROW
    }

    fn too_soon(&self) -> bool {
        self.run_view
            .came
            .is_some_and(|came| came.elapsed() < SETTLE)
    }

    /// The list and what is beside it.
    pub(super) fn render_run(
        &mut self,
        run: &Rc<InboxRun>,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.note_run_step(run, window, cx);
        let shows_page = run.phase == InboxRunPhase::Item
            && run.step().is_some_and(|step| {
                step.entries.len() == 1 && step.entries[0].row["page"].is_object()
            });
        if !shows_page {
            self.hide_live_page(cx);
        }
        let card = match (run.phase, run.current()) {
            (InboxRunPhase::Start, _) => "start".to_string(),
            (InboxRunPhase::End, _) => "end".to_string(),
            (_, Some(InboxStepId::One(key))) => format!("item:{key}"),
            (_, Some(InboxStepId::Finished(project))) => format!("finished:{project}"),
            (_, None) => "none".to_string(),
        };
        let has_list = self.has_run_list();
        self.note_catch_up_card(card, shows_page && has_list, cx);
        let pane = match run.phase {
            InboxRunPhase::Start => self.render_run_start(run, p, cx),
            InboxRunPhase::Item => self.render_run_item(run, p, window, cx),
            InboxRunPhase::End => self.render_run_end(run, p, cx),
        };
        // A page that has the list's room slides it away; every other card shows it.
        let share = self.look().list_share();
        let list = (has_list && share > 0.0).then(|| {
            div()
                .flex_shrink_0()
                .h_full()
                .ml(at(-self.run_list_width() * (1.0 - share)))
                .child(self.render_run_list(run, p, cx))
        });
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(div().flex_shrink_0().w_full().h(px(2.0)).mt(px(-1.0)).when(
                run.phase != InboxRunPhase::Start,
                |line| {
                    line.child(
                        div()
                            .h_full()
                            .w(relative(run.progress()))
                            .bg(hsla(p.foreground)),
                    )
                },
            ))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    .overflow_hidden()
                    .children(list)
                    .child(v_flex().flex_1().min_w_0().h_full().pt(at(8.0)).child(pane)),
            )
            .children(self.catch_up_pulse())
            .into_any_element()
    }

    /// Another item, the start or the end came on screen: what was open on the last one is put
    /// away and the keys are the page's again.
    fn note_run_step(&mut self, run: &InboxRun, window: &mut Window, cx: &mut Context<Self>) {
        let now = Some((run.phase, run.current().cloned()));
        if self.run_view.shown == now {
            return;
        }
        self.close_run_reply(cx);
        if self.run_view.shown.is_none() {
            self.run_view.began = Some(Instant::now());
        }
        self.run_view.shown = now;
        self.run_view.came = Some(Instant::now());
        self.run_view.ticks.clear();
        self.run_view.reveal.set(true);
        self.take_keyboard_after_draw(window, cx);
        cx.defer_in(window, |this, window, cx| this.start_writing(window, cx));
    }

    /// Reply or Ask for changes from a row's menu: the item is on screen now, so its box opens.
    fn start_writing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let write = app.update(cx, |app, _| app.take_inbox_write());
        let item = self.run(cx).and_then(|run| self.run_item(&run));
        let (Some((key, write)), Some((on, row))) = (write, item) else {
            return;
        };
        if on != InboxStepId::One(key) {
            return;
        }
        match write {
            InboxWrite::Reply => self.open_run_reply(&on, window, cx),
            InboxWrite::Change => self.ask_for_change(text(&row, "title"), cx),
        }
    }

    /// The run is over or was stopped.
    pub(super) fn note_no_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_view.shown.is_none() {
            return;
        }
        self.close_run_reply(cx);
        self.hide_live_page(cx);
        self.run_view = RunView::default();
        self.take_keyboard_after_draw(window, cx);
    }

    /// The page stays, but its window shows something else now. The next draw brings its Live page
    /// back.
    #[cfg(not(ghostex_web))]
    pub(crate) fn off_screen(&mut self, cx: &mut Context<Self>) {
        self.hide_live_page(cx);
    }

    /// Windows tells the window of a focus change at once, which a window being drawn can't hear.
    fn take_keyboard_after_draw(&self, window: &Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| this.take_keyboard(window, cx));
    }

    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        live_page::reclaim_keyboard(window);
        window.focus(&self.focus, cx);
    }

    /// What is on screen, when it is one item.
    fn run_item(&self, run: &InboxRun) -> Option<(InboxStepId, Value)> {
        let step = run.step()?;
        match step.entries.as_slice() {
            [only] => Some((InboxStepId::One(only.key.clone()), only.row.clone())),
            _ => None,
        }
    }

    /// A press on a button gives it the keyboard; the keys stay the run's, so Enter starts it
    /// after a project was ticked.
    pub(super) fn keep_run_keys(
        &mut self,
        _: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reply_has_keyboard(window, cx) && !self.live_page_types(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    pub(super) fn run_stop(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        parts::RunButton::new("Stop")
            .key("Esc")
            .tip("The rest stays in your Inbox")
            .draw("inbox-run-stop", p)
            .on_click(cx.listener(|this, _, _, cx| this.stop_run(cx)))
            .into_any_element()
    }

    pub(super) fn stop_run(&mut self, cx: &mut Context<Self>) {
        self.with_app(cx, |app, cx| app.stop_inbox_run(cx));
    }

    fn run_step(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut InboxRun) + 'static) {
        self.with_app(cx, move |app, cx| app.with_inbox_run(change, cx));
    }

    fn undo_run(&mut self, cx: &mut Context<Self>) {
        self.with_app(cx, |app, cx| app.inbox_run_undo(cx));
    }

    fn run_later(&mut self, on: InboxStepId, cx: &mut Context<Self>) {
        if !self.too_soon() {
            self.with_app(cx, move |app, cx| app.inbox_run_later(&on, cx));
        }
    }

    fn run_answer(
        &mut self,
        on: InboxStepId,
        mark: InboxMark,
        label: String,
        command: Value,
        cx: &mut Context<Self>,
    ) {
        if !self.too_soon() {
            self.with_app(cx, move |app, cx| {
                app.inbox_run_answer(&on, mark, &label, command, cx)
            });
        }
    }

    /// Approve, Seen or Mark all seen: the item's own next step.
    fn run_next(&mut self, run: &InboxRun, cx: &mut Context<Self>) {
        if self.too_soon() {
            return;
        }
        if run.answered_elsewhere() {
            self.run_step(cx, InboxRun::advance);
            return;
        }
        if let Some((on, row)) = self.run_item(run) {
            let approve = &row["review"]["approve"]["command"];
            if approve.is_object() {
                self.run_answer(
                    on,
                    InboxMark::Approved,
                    "Approved".into(),
                    approve.clone(),
                    cx,
                );
                return;
            }
        }
        let Some(on) = run.current().cloned() else {
            return;
        };
        if run.step().is_some_and(|step| {
            step.entries
                .iter()
                .all(|entry| entry.row["finished"] == true)
        }) {
            self.with_app(cx, move |app, cx| app.inbox_run_read(&on, "Seen", cx));
        }
    }

    /// The reply or the ticks of the item on screen, on their way.
    fn run_send_reply(&mut self, extra: (&str, Value), cx: &mut Context<Self>) {
        let Some(run) = self.run(cx) else { return };
        let Some((on, row)) = self.run_item(&run) else {
            return;
        };
        let mut command = row["reply"]["command"].clone();
        // Before the words are put away, or they would go nowhere.
        if !command.is_object() || self.too_soon() {
            return;
        }
        let words = if extra.0 == "picks" {
            "Answered"
        } else {
            "Replied"
        };
        command[extra.0] = extra.1;
        if let InboxStepId::One(key) = &on {
            self.run_view.drafts.remove(key);
        }
        self.run_view.reply = None;
        self.run_answer(on, InboxMark::Answered, words.into(), command, cx);
    }

    /// The keys of the page while a run is on. Whether it took this one.
    pub(super) fn on_run_key(
        &mut self,
        run: &InboxRun,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &event.keystroke;
        let plain = !keys.modifiers.modified();
        if self.reply_has_keyboard(window, cx) {
            if keys.key == "escape" && plain {
                self.close_run_reply(cx);
                self.take_keyboard(window, cx);
                cx.notify();
                return true;
            }
            return false;
        }
        if let Some(took) = self.live_page_key(event, window, cx) {
            return took;
        }
        if keys.key == "escape" && plain {
            self.stop_run(cx);
            return true;
        }
        // A key held down goes through nothing on its own.
        if event.is_held {
            return false;
        }
        let on_page = self.focus.is_focused(window);
        if bound("catchUpUndo", keys) && run.undoable().is_some() {
            self.undo_run(cx);
            return true;
        }
        let number = keys
            .key
            .parse::<usize>()
            .ok()
            .filter(|number| plain && *number > 0);
        match run.phase {
            InboxRunPhase::Start => {
                if keys.key == "enter" && plain && on_page && run.left() > 0 {
                    self.run_step(cx, |run| run.begin(None));
                    return true;
                }
                let part = number.and_then(|number| run.parts().get(number - 1).copied());
                if let Some((part, _)) = part {
                    self.run_step(cx, move |run| run.begin(Some(part)));
                    return true;
                }
                false
            }
            InboxRunPhase::End => {
                if keys.key == "enter" && plain && on_page {
                    self.leave_run_end(run, cx);
                    return true;
                }
                false
            }
            InboxRunPhase::Item => self.on_item_key(run, event, on_page, number, window, cx),
        }
    }

    fn on_item_key(
        &mut self,
        run: &InboxRun,
        event: &KeyDownEvent,
        on_page: bool,
        number: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &event.keystroke;
        if run.answered_elsewhere() {
            let next = bound("catchUpRead", keys)
                || bound("catchUpLater", keys)
                || (keys.key == "enter" && on_page && !keys.modifiers.modified());
            if next {
                self.run_next(run, cx);
            }
            return next;
        }
        if keys.key == "right" && keys.modifiers.shift && keys.modifiers.number_of_modifiers() == 1
        {
            let Some(project) = run.can_skip().map(|project| project.key.clone()) else {
                return false;
            };
            self.with_app(cx, move |app, cx| app.inbox_run_skip(&project, cx));
            return true;
        }
        if bound("catchUpRead", keys) {
            self.run_next(run, cx);
            return true;
        }
        if bound("catchUpLater", keys) {
            if let Some(on) = run.current().cloned() {
                self.run_later(on, cx);
            }
            return true;
        }
        let Some((on, row)) = self.run_item(run) else {
            return false;
        };
        if row["busy"] == true {
            return false;
        }
        if bound("catchUpReply", keys) && row["reply"].is_object() {
            self.open_run_reply(&on, window, cx);
            return true;
        }
        if bound("inboxSnooze", keys) && row["snooze"].is_array() {
            self.show_run_snooze(&on, &row, None, window, cx);
            return true;
        }
        let place = ANSWER_KEYS
            .iter()
            .position(|id| bound(id, keys))
            .or(number.filter(|number| *number > 4).map(|number| number - 1));
        if let Some(place) = place {
            return self.pick_run_answer(on, &row, place, cx);
        }
        if keys.key == "enter" && on_page && !self.run_view.ticks.is_empty() {
            self.send_run_ticks(&row, cx);
            return true;
        }
        false
    }

    /// The answer in `place`, or its tick where several can be picked. Whether there is one.
    fn pick_run_answer(
        &mut self,
        on: InboxStepId,
        row: &Value,
        place: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if row["choices"].get(place).is_some() {
            if !self.run_view.ticks.remove(&place) {
                self.run_view.ticks.insert(place);
            }
            cx.notify();
            return true;
        }
        let answer = &row["answers"][place];
        if !answer["command"].is_object() {
            return false;
        }
        let label = text(answer, "label").to_string();
        let command = answer["command"].clone();
        if answer["opensChat"] == true && !self.too_soon() {
            self.with_app(cx, move |app, cx| {
                app.inbox_run_answer_in_chat(&on, &label, command, cx)
            });
            return true;
        }
        self.run_answer(on, InboxMark::Answered, label, command, cx);
        true
    }

    fn send_run_ticks(&mut self, row: &Value, cx: &mut Context<Self>) {
        let picks: Vec<&Value> = self
            .run_view
            .ticks
            .iter()
            .filter_map(|place| row["choices"].get(*place).map(|choice| &choice["label"]))
            .collect();
        if !picks.is_empty() {
            self.run_send_reply(("picks", json!(picks)), cx);
        }
    }

    /// The end's own button: on to what is left, or back to the list.
    fn leave_run_end(&mut self, run: &InboxRun, cx: &mut Context<Self>) {
        if run.rest() > 0 {
            self.run_step(cx, InboxRun::go_on);
        } else {
            self.stop_run(cx);
        }
    }
}

/// What an item is called in the line over it.
fn kind_label(row: &Value) -> &'static str {
    match InboxPart::of(row) {
        InboxPart::Review => "To review",
        InboxPart::Finished => "Finished",
        InboxPart::Page => "Live page",
        InboxPart::Quick => match text(row, "kind") {
            "approval" => "Approval",
            "todo" => "To-do",
            "blocked" => "Blocked",
            "wait" => "Waiting",
            _ => "Question",
        },
    }
}
