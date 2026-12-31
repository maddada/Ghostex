//! Catch up on the Inbox page: the list stays at the left and each item opens beside it, from a
//! start that says how much there is to an end that says what was done. gx-core `inbox_run.rs` has
//! the rules and the decision, gx_store/inbox/run.rs keeps the run; this folder draws it: the list
//! (list.rs), the start and the end (ends.rs), an item (item.rs) with the row over it (top_row.rs)
//! and its bar (bar.rs, page_bar.rs), and the Live page in it (live_page.rs, live_page_web.rs), also
//! alone in the window (full_page.rs), with the ones opened ahead (pages_ahead.rs).

mod bar;
mod deck;
mod ends;
mod floating;
mod full_page;
mod item;
mod list;
#[cfg(not(ghostex_web))]
#[path = "live_page.rs"]
mod live_page;
#[cfg(ghostex_web)]
#[path = "live_page_web.rs"]
mod live_page;
mod page_bar;
#[cfg(not(ghostex_web))]
mod pages_ahead;
mod parts;
mod secret;
mod top_row;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use ghostex_gx_chat_core::extras::inbox_hints;
use ghostex_gx_core::{
    InboxMark, InboxPart, InboxRun, InboxRunEntry, InboxRunKind, InboxRunPhase, InboxStepId,
};
use ghostex_islands_core::spring::Spring;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px, relative,
};
use gpui_component::input::TextareaState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use web_time::{Duration, Instant};

pub(super) use bar::run_dismiss;

use super::motion::{Side, SplitFrame, finished_name, row_name};
use super::page::InboxPage;
use super::parts::{LOOK_AT_FINISHED, at};
use super::rows::text;
use crate::app::gx_store::{AS_WORDS, InboxWrite};
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_chat::keyboard::matches_configured_inbox_hotkey as bound;
use crate::app::native_chat::low_room::{AROUND_PAGE, is_low};
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_sidebar::menus::MenuOwner;
use crate::app::panel_motion::{panel_motion_duration, panel_spring};
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

/// The list beside an item, and on a page narrower than `NARROW`.
const LIST_WIDTH: f32 = 336.0;
const LIST_WIDTH_NARROW: f32 = 290.0;
/// What of the list beside an item is not a row's title: the icon before it, the time after it.
const BESIDE_TITLE: f32 = 90.0;
const NARROW: f32 = 920.0;
/// A page narrower than this has no room for a list beside the item.
const NO_LIST: f32 = 640.0;
/// How long an item is on screen before it can be answered, so a second press meant for the one
/// before never answers it.
const SETTLE: Duration = Duration::from_millis(250);
/// The same for a card that floats, which is as long as on a chat's (native_chat/notice_card.rs).
const SETTLE_FLOATING: Duration = Duration::from_millis(400);
const ANSWER_KEYS: [&str; 4] = [
    "catchUpAnswer1",
    "catchUpAnswer2",
    "catchUpAnswer3",
    "catchUpAnswer4",
];

pub(in crate::app::native_inbox) struct ReplyBox {
    /// Whether its words are a reply or go with a suggestion into the queue.
    write: InboxWrite,
    input: Entity<TextareaState>,
    _events: Subscription,
}

/// What [`InboxPage`] captures of an open Inbox card / Catch up item before a restart, so it can
/// reopen at the exact same scroll position, ticks, and unsent reply/comment text (never secrets).
#[cfg(not(ghostex_web))]
#[derive(Clone, Debug, Default)]
pub(crate) struct InboxRunUiSnapshot {
    pub(crate) scroll_y: f32,
    pub(crate) wants_full: bool,
    pub(crate) reply_write: Option<InboxWrite>,
    pub(crate) reply_text: Option<String>,
    pub(crate) tick_labels: Vec<String>,
}

/// Pending UI state to restore on the matching Inbox item once it draws after a restart.
#[cfg(not(ghostex_web))]
#[derive(Clone, Debug)]
pub(crate) struct PendingInboxRunUiRestore {
    pub(crate) item_key: String,
    pub(crate) scroll_y: f32,
    pub(crate) wants_full: bool,
    pub(crate) reply_write: Option<InboxWrite>,
    pub(crate) reply_text: Option<String>,
    pub(crate) tick_labels: Vec<String>,
}

/// What the page itself keeps of the run it draws.
#[derive(Default)]
pub(in crate::app::native_inbox) struct RunView {
    /// What was drawn beside the list last, and when it came.
    shown: Option<(InboxRunPhase, Option<InboxStepId>)>,
    came: Option<Instant>,
    /// What the floating card asks: its row can come to ask something else while it is open.
    asks: Option<String>,
    /// The last press on the card began before it took answers.
    pressed_early: Cell<bool>,
    reply: Option<ReplyBox>,
    /// The private field of the secret request on screen.
    secret: Option<secret::SecretBox>,
    /// The fields of the requests that were closed without an answer, with what was typed in them.
    secrets_aside: Vec<secret::SecretBox>,
    /// The words of a reply or comment that was put aside, by its item.
    drafts: HashMap<(String, InboxWrite), String>,
    /// The answers ticked where several can be.
    ticks: BTreeSet<usize>,
    /// Scroll handle for the floating notice card's body (`floating.rs`).
    card_scroll: ScrollHandle,
    /// One-shot vertical scroll offset (pixels from top) restored after a restart on the floating
    /// notice card once layout knows its scrollable height.
    restore_card_scroll_y: Rc<Cell<Option<f32>>>,
    /// One-shot UI state (ticks, reply box text, scroll, full-page mode) restored on the reopened
    /// item after a restart.
    #[cfg(not(ghostex_web))]
    pending_restore: Option<PendingInboxRunUiRestore>,
    snooze_button: MenuOwner,
    more_button: MenuOwner,
    /// What was on the page under the floating card, for its glass.
    card_glass: Option<crate::app::helpers::FrozenGlass>,
    /// The done row under the pointer, which shows its Restore.
    hovered: Option<String>,
    list_scroll: ScrollHandle,
    follows_focus: crate::app::element::FollowsFocus,
    steady: crate::app::native_chat::steady_list::SteadyList,
    lines: std::cell::RefCell<Option<Rc<list::RunLines>>>,
    folds: crate::app::native_inbox::folds::FoldMotions,
    /// The list still has to be scrolled to the row that is open.
    reveal: Rc<Cell<bool>>,
    /// Where it scrolls to for that, and the glide it is on with when that last moved.
    scroll_to: Rc<Cell<Option<f32>>>,
    scrolling: Option<(Spring, Instant)>,
    /// The reader wants pages alone in the window, and has the top row over one now.
    wants_full: bool,
    peeks: bool,
    live: live_page::LivePage,
}

impl InboxPage {
    /// The Live page browser currently mounted in Inbox Catch up, if any (for quit flush).
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_live_page_surface(&self) -> Option<Entity<crate::app::element::CefSurface>> {
        self.run_view.live.surface()
    }

    /// Captures scroll position, ticked choices, full-page mode, and any non-secret reply/comment
    /// draft for the currently open Inbox item (for reopening at the same spot after a restart).
    /// Takes `run` and `floats` directly from the caller (`GhostexGpuiApp`) so calling this during
    /// `flush_gpui_quit_persistence` never re-entrantly reads `GhostexGpuiApp` while it is being
    /// updated.
    #[cfg(not(ghostex_web))]
    pub(crate) fn open_run_ui_snapshot(
        &self,
        run: &InboxRun,
        floats: bool,
        cx: &gpui::App,
    ) -> InboxRunUiSnapshot {
        let scroll_y = if floats {
            (-f32::from(self.run_view.card_scroll.offset().y)).max(0.0)
        } else {
            self.deck.text.scroll_y()
        };
        let (reply_write, reply_text) = if let Some(reply) = &self.run_view.reply {
            let text = reply.input.read(cx).value().to_string();
            (Some(reply.write), Some(text))
        } else if let Some(InboxStepId(key)) = run.current() {
            // Also keep an unsent draft put aside for the current item, if any.
            let found = [InboxWrite::Reply, InboxWrite::Comment]
                .into_iter()
                .find_map(|write| {
                    self.run_view
                        .drafts
                        .get(&(key.clone(), write))
                        .filter(|words| !words.is_empty())
                        .map(|words| (write, words.clone()))
                });
            match found {
                Some((write, words)) => (Some(write), Some(words)),
                None => (None, None),
            }
        } else {
            (None, None)
        };
        let tick_labels = self
            .run_item(run)
            .map(|(_, row)| self.run_picks(&row))
            .unwrap_or_default();
        InboxRunUiSnapshot {
            scroll_y,
            wants_full: self.run_view.wants_full,
            reply_write,
            reply_text,
            tick_labels,
        }
    }

    /// Stages UI state to restore once the reopened Inbox item draws after a restart.
    #[cfg(not(ghostex_web))]
    pub(crate) fn stage_run_ui_restore(&mut self, restore: PendingInboxRunUiRestore) {
        if let (Some(write), Some(text)) = (restore.reply_write, restore.reply_text.as_ref()) {
            if !text.is_empty() {
                self.run_view
                    .drafts
                    .insert((restore.item_key.clone(), write), text.clone());
            }
        }
        self.run_view.wants_full = restore.wants_full;
        self.run_view.pending_restore = Some(restore);
    }

    pub(super) fn run(&self, cx: &gpui::App) -> Option<Rc<InboxRun>> {
        self.app.upgrade()?.read(cx).inbox_run()
    }

    /// The page's width in lengths of its own (`at`): larger text leaves it less room.
    pub(super) fn page_width(&self) -> f32 {
        self.page_bounds.get().map_or(f32::MAX, |bounds| {
            f32::from(bounds.size.width) / chat_scale()
        })
    }

    /// The page has no room to spare around an item (native_chat/inbox_catch_up/low_room.rs).
    pub(super) fn run_is_low(&self) -> bool {
        is_low(self.page_width(), self.page_height() + AROUND_PAGE)
    }

    /// The page's height, in the same lengths as `page_width`.
    fn page_height(&self) -> f32 {
        self.page_bounds.get().map_or(f32::MAX, |bounds| {
            f32::from(bounds.size.height) / chat_scale()
        })
    }

    fn is_narrow(&self) -> bool {
        self.page_width() < NARROW
    }

    fn too_soon(&self) -> bool {
        let settle = match self.run_view.asks {
            Some(_) => SETTLE_FLOATING,
            None => SETTLE,
        };
        (self.run_view.came).is_some_and(|came| came.elapsed() < settle)
    }

    /// Where the list and the item stand this frame, on their way or at rest.
    pub(super) fn step_split(
        &mut self,
        run: Option<&Rc<InboxRun>>,
        cx: &mut Context<Self>,
    ) -> SplitFrame {
        // In the window's own points, as everything of the move is.
        let page = (self.page_bounds.get()).map(|bounds| f32::from(bounds.size.width));
        let list = if self.has_run_list() {
            f32::from(at(self.run_list_width() * self.look().list_share()))
        } else {
            0.0
        };
        self.split.title = at(self.run_list_width() - BESIDE_TITLE);
        let split = self.split.sample(
            run,
            page.map_or(0.0, |page| (page - list).max(0.0)),
            cx.reduce_motion() || panel_motion_duration().is_zero() || page.is_none(),
            [&self.scroll, &self.run_view.list_scroll],
            Instant::now(),
        );
        let leaves = run.is_none() && split.moving();
        self.look_mut().stand_aside(px(split.aside()), leaves);
        if split.turned {
            let drawn = run.or(self.split.leaving());
            let rows = drawn.and_then(|run| run.current().cloned().zip(run.step()));
            let rows = rows.map_or(Vec::new(), |(on, step)| {
                // The finished rows of a project can be one line in the list alone.
                let folded = (step.entry.part == InboxPart::Finished)
                    .then(|| finished_name(&step.entry.project));
                [Some(row_name(&on.0)), folded]
                    .into_iter()
                    .flatten()
                    .collect()
            });
            self.split.hold(rows);
        }
        split
    }

    /// The list and what is beside it. `leaving` while they make room for the list `alone`, which
    /// is drawn too as long as they move.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_run(
        &mut self,
        run: &Rc<InboxRun>,
        leaving: bool,
        split: &SplitFrame,
        alone: Option<AnyElement>,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !leaving {
            self.note_run_step(run, window, cx);
        }
        if split.turned && !leaving {
            // Its row keeps its place on screen instead.
            self.run_view.reveal.set(false);
        }
        let scrolls = self.scroll_run_list(cx);
        let shows_page = self.run_shows_page(run);
        if !shows_page {
            self.hide_live_page(cx);
        }
        let card = match (run.phase, run.current()) {
            (InboxRunPhase::Start, _) => "start".to_string(),
            (InboxRunPhase::End, _) => "end".to_string(),
            (_, Some(InboxStepId(key))) => format!("item:{key}"),
            (_, None) => "none".to_string(),
        };
        let has_list = self.has_run_list();
        self.note_catch_up_card(card, shows_page, has_list, cx);
        self.look_mut().low = self.run_is_low();
        let pane = match run.phase {
            InboxRunPhase::Start => self.render_run_start(run, p, cx),
            InboxRunPhase::Item => self.render_run_item(run, p, window, cx),
            InboxRunPhase::End => self.render_run_end(run, p, window, cx),
        };
        let bare = self.look().is_bare();
        self.step_run_folds(run, cx);
        let list = (has_list && !bare).then(|| {
            div()
                .flex_shrink_0()
                .h_full()
                .when(split.moving(), |list| list.w_full())
                .child(self.render_run_list(run, split, p, window, cx))
        });
        let pane = v_flex()
            .min_w_0()
            .h_full()
            .when(!shows_page, |pane| pane.pt(at(8.0)))
            .child(pane);
        let sides = h_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_stretch()
            .overflow_hidden();
        let sides = if split.moving() {
            self.moving_sides(sides, leaving, split, alone, list, pane)
        } else {
            sides.children(list).child(pane.flex_1())
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .h(px(if bare { 0.0 } else { 2.0 }))
                    .mt(px(if bare { 0.0 } else { -1.0 }))
                    .when(run.phase != InboxRunPhase::Start && !bare, |line| {
                        line.child(
                            div()
                                .h_full()
                                .w(relative(run.progress()))
                                .when(split.moving(), |line| line.opacity(split.pane.opened))
                                .bg(hsla(p.foreground)),
                        )
                    }),
            )
            .child(sides)
            .children(self.catch_up_pulse(split.moving() || scrolls))
            .into_any_element()
    }

    /// Both lists up to the edge they share with the item, which moves in or out with it. A press
    /// reaches the list that is seen, which is the last one here.
    fn moving_sides(
        &self,
        sides: gpui::Div,
        leaving: bool,
        split: &SplitFrame,
        alone: Option<AnyElement>,
        beside: Option<gpui::Div>,
        pane: gpui::Div,
    ) -> gpui::Div {
        let edge = (at(self.page_width()) - px(split.pane.extent)).max(px(0.0));
        let pressed = split.pressed();
        let layer = |list: AnyElement, side: Side| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(edge)
                .overflow_hidden()
                .opacity(split.shows(side))
                .when(side == pressed, |layer| layer.occlude())
                .child(list)
        };
        let beside = beside.map(|list| list.into_any_element());
        let alone = alone.map(|list| layer(list, Side::Alone));
        let beside = beside.map(|list| layer(list, Side::Beside));
        let (under, over) = match pressed {
            Side::Beside => (alone, beside),
            Side::Alone => (beside, alone),
        };
        sides.children(under).children(over).child(
            div()
                .absolute()
                .top_0()
                .left(edge)
                .h_full()
                .w(px(split.pane.content_extent))
                .child(pane.size_full())
                .when(leaving, |pane| {
                    pane.child(div().absolute().inset_0().occlude())
                }),
        )
    }

    /// Moves the list on to the row that is open. Whether it still has a way to go.
    fn scroll_run_list(&mut self, cx: &mut Context<Self>) -> bool {
        let view = &mut self.run_view;
        let scroll = &view.list_scroll;
        let now = Instant::now();
        let to = view.scroll_to.take();
        if to.is_none() && view.scrolling.is_none() {
            return false;
        }
        let mut offset = scroll.offset();
        if let Some(to) = to {
            let mut spring = Spring::new(f32::from(offset.y), panel_spring());
            spring.to(to);
            view.scrolling = Some((spring, now));
        }
        let Some((mut spring, last)) = view.scrolling.take() else {
            return false;
        };
        // The reader scrolls it: it is theirs.
        if (f32::from(offset.y) - spring.value).abs() > 0.5 {
            return false;
        }
        if cx.reduce_motion() || panel_motion_duration().is_zero() {
            spring.snap(spring.target);
        } else {
            spring.step(now.saturating_duration_since(last).as_secs_f32().min(0.05));
        }
        offset.y = px(spring.value);
        scroll.set_offset(offset);
        let more = !spring.settled();
        view.scrolling = more.then_some((spring, now));
        more
    }

    /// Another item, the start or the end came on screen: what was open on the last one is put
    /// away and the keys are the page's again.
    fn note_run_step(&mut self, run: &InboxRun, window: &mut Window, cx: &mut Context<Self>) {
        let now = Some((run.phase, run.current().cloned()));
        if self.run_view.shown == now {
            return;
        }
        self.close_run_reply(cx);
        self.run_view.shown = now;
        self.run_view.came = Some(Instant::now());
        self.run_view.asks = None;
        self.run_view.ticks.clear();
        self.run_view
            .card_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        self.run_view.restore_card_scroll_y.set(None);
        #[cfg(not(ghostex_web))]
        if let Some(pending) = self.run_view.pending_restore.take() {
            if run.current().is_some_and(|on| on.0 == pending.item_key) {
                if let Some((_, row)) = self.run_item(run) {
                    if !pending.tick_labels.is_empty() {
                        let choices = row["choices"].as_array().into_iter().flatten();
                        self.run_view.ticks = choices
                            .enumerate()
                            .filter(|(_, choice)| {
                                pending
                                    .tick_labels
                                    .iter()
                                    .any(|label| choice["label"] == label.as_str())
                            })
                            .map(|(place, _)| place)
                            .collect();
                    }
                }
                self.run_view.wants_full = pending.wants_full;
                if pending.scroll_y > 0.5 {
                    if self.run_floats(cx) {
                        self.run_view
                            .restore_card_scroll_y
                            .set(Some(pending.scroll_y));
                    } else {
                        self.deck.text.restore_scroll_y(pending.scroll_y);
                    }
                }
            }
        }
        self.run_view.reveal.set(true);
        self.put_secret_aside(cx);
        self.take_keyboard_after_draw(window, cx);
        cx.defer_in(window, |this, window, cx| {
            this.open_run_secret(window, cx);
            this.start_writing(window, cx)
        });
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
        if on != InboxStepId(key) {
            return;
        }
        match write {
            InboxWrite::Reply | InboxWrite::Comment => self.open_run_reply(&on, write, window, cx),
            InboxWrite::Ticks => {
                self.take_unsent_reply(&on, write, cx);
                cx.notify();
            }
            InboxWrite::Change => self.ask_for_change(text(&row, "title"), cx),
        }
    }

    /// The run is over or was stopped: the keys are the list's again at once, and what was beside
    /// it is put away when it is `gone` from the screen.
    pub(super) fn note_no_run(&mut self, gone: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_view.shown.is_some() {
            self.close_run_reply(cx);
            self.run_view.shown = None;
            if let Some(glass) = self.run_view.card_glass.take() {
                glass.forget(cx);
            }
            self.put_secret_aside(cx);
            self.take_keyboard_after_draw(window, cx);
        }
        if gone && self.run_view.came.is_some() {
            self.hide_live_page(cx);
            // What was written and not sent is there when its item is opened again, and the next
            // Catch up starts with the pages that are open and tries again to make a browser.
            #[cfg(not(ghostex_web))]
            {
                self.run_view.live.failed = false;
            }
            self.run_view = RunView {
                drafts: std::mem::take(&mut self.run_view.drafts),
                secrets_aside: std::mem::take(&mut self.run_view.secrets_aside),
                #[cfg(not(ghostex_web))]
                live: std::mem::take(&mut self.run_view.live),
                ..RunView::default()
            };
        }
    }

    /// The run on screen, also while its item leaves.
    fn run_drawn(&self, cx: &gpui::App) -> Option<Rc<InboxRun>> {
        self.run(cx).or_else(|| self.split.leaving().cloned())
    }

    /// The page stays, but its window shows something else now. The next draw brings its Live page
    /// back.
    #[cfg(not(ghostex_web))]
    pub(crate) fn off_screen(&mut self, cx: &mut Context<Self>) {
        self.hide_live_page(cx);
        self.run_view.live.ahead.close(cx);
    }

    /// Windows tells the window of a focus change at once, which a window being drawn can't hear.
    fn take_keyboard_after_draw(&self, window: &Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| this.take_keyboard(window, cx));
    }

    fn take_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        live_page::reclaim_keyboard(window);
        window.focus(&self.focus, cx);
    }

    /// Whether the item on screen is a Live page.
    fn run_shows_page(&self, run: &InboxRun) -> bool {
        run.phase == InboxRunPhase::Item
            && (run.step()).is_some_and(|step| step.entry.row["page"].is_object())
    }

    /// The item on screen.
    fn run_item(&self, run: &InboxRun) -> Option<(InboxStepId, Value)> {
        run.step().map(|step| (step.id, step.entry.row.clone()))
    }

    /// A press on a button gives it the keyboard; the keys stay the run's, so Enter starts it
    /// after a project was ticked.
    pub(super) fn keep_run_keys(
        &mut self,
        _: &gpui::MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.reply_has_keyboard(window, cx)
            && !self.secret_has_keyboard(window, cx)
            && !self.live_page_types(window, cx)
        {
            window.focus(&self.focus, cx);
        }
    }

    pub(super) fn run_stop(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        parts::RunButton::new("Stop")
            .key("Esc")
            .tip("The rest stays in your Inbox")
            .draw("inbox-run-stop", p)
            .on_click(cx.listener(|this, _, _, cx| {
                this.leave_past_preview(cx, |this, cx| this.stop_run(cx))
            }))
            .into_any_element()
    }

    /// Clear all, over the Catch up through what finished.
    pub(super) fn run_clear(
        &self,
        run: &InboxRun,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if run.phase != InboxRunPhase::Item || run.clearable().is_empty() {
            return None;
        }
        let clear = super::parts::clear_button("inbox-run-clear", p).on_click(cx.listener(
            |this, _, _, cx| {
                this.with_app(cx, |app, cx| app.inbox_run_clear(cx));
            },
        ));
        Some(clear.into_any_element())
    }

    pub(super) fn stop_run(&mut self, cx: &mut Context<Self>) {
        self.with_app(cx, |app, cx| app.stop_inbox_run(cx));
    }

    fn run_step(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut InboxRun) + 'static) {
        self.with_app(cx, move |app, cx| app.with_inbox_run(change, cx));
    }

    /// A row of the list, or of a card's own list, was clicked.
    fn pick_run_step(&mut self, id: InboxStepId, cx: &mut Context<Self>) {
        let InboxStepId(item) = &id;
        self.catch_up_picked(item);
        self.run_step(cx, move |run| {
            if run.is_done(&id) {
                run.look(id);
            } else {
                run.open(id);
            }
        });
    }

    /// Restore on the done item `key`.
    fn restore_run_item(&mut self, key: String, cx: &mut Context<Self>) {
        self.with_app(cx, move |app, cx| app.inbox_run_restore(&key, cx));
    }

    /// What puts the done `entry` back: its label, what it does, and both as an icon's tip.
    fn run_restore_words(entry: &InboxRunEntry) -> (&'static str, &'static str, &'static str) {
        let command = match entry.mark {
            Some(InboxMark::Answered) => json!({ "type": "takeBackAnswer" }),
            _ => Value::Null,
        };
        (
            inbox_hints::restore_label(&command),
            inbox_hints::restore_hint(&command),
            inbox_hints::restore_tip(&command),
        )
    }

    /// Whether the done `entry` can be open again, or in words why not.
    fn run_restores(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        cx: &gpui::App,
    ) -> Result<(), &'static str> {
        let can =
            (self.app.upgrade()).is_some_and(|app| app.read(cx).inbox_run_can_restore(run, entry));
        match entry.mark {
            _ if can => Ok(()),
            Some(InboxMark::Approved) => Err(inbox_hints::STAYS_APPROVED),
            Some(InboxMark::Answered) => Err(inbox_hints::STAYS_ANSWERED),
            _ => Err(inbox_hints::STAYS_CLOSED),
        }
    }

    /// What a press in the list brought on screen opens as a clicked item does.
    /// The press itself runs after this ([`Self::with_app`]).
    fn note_picked_step(&mut self, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = page.update(cx, |page, cx| {
                let on = page.run(cx).and_then(|run| run.current().cloned());
                if let Some(InboxStepId(item)) = on {
                    page.catch_up_picked(&item);
                }
            });
        });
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

    /// The bar's last seat: Seen, or on to the next with this one left waiting. It never approves or
    /// answers, so it takes every press, however fast they come.
    fn run_next(&mut self, run: &InboxRun, cx: &mut Context<Self>) {
        if run.answered_elsewhere() {
            self.run_step(cx, InboxRun::advance);
            return;
        }
        let Some((on, row)) = self.run_item(run) else {
            return;
        };
        if row["busy"] == true {
            return;
        }
        match bar::run_seen(&row) {
            Some(_) if row["finished"] == true => {
                self.with_app(cx, move |app, cx| app.inbox_run_read(&on, "Read", cx));
            }
            Some(seen) => self.with_app(cx, move |app, cx| {
                app.inbox_run_answer(&on, InboxMark::NotNeeded, "Seen", seen, cx)
            }),
            None if self.run_floats(cx) => {}
            None => self.run_later(on, cx),
        }
    }

    /// What was written for the item on screen, what was ticked on it, or both, on their way: words
    /// beside ticks are the note that goes with them.
    fn run_send_reply(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.run(cx) else { return };
        let Some((on, row)) = self.run_item(&run) else {
            return;
        };
        let write = (self.run_view.reply.as_ref()).map_or(InboxWrite::Reply, |reply| reply.write);
        let mut command = match write {
            InboxWrite::Comment => row["comment"]["command"].clone(),
            _ => row["reply"]["command"].clone(),
        };
        // Before the words are put away, or they would go nowhere.
        if !command.is_object() || self.too_soon() {
            return;
        }
        let words = self.run_reply_words(cx);
        let picks = match write {
            InboxWrite::Comment => Vec::new(),
            _ => self.run_picks(&row),
        };
        if words.is_empty() && picks.is_empty() && write != InboxWrite::Comment {
            return;
        }
        let said = if write == InboxWrite::Comment {
            crate::app::gx_store::queued_in(&row)
        } else if picks.is_empty() {
            "Replied".to_string()
        } else {
            "Answered".to_string()
        };
        if !picks.is_empty() && !words.is_empty() && row["takesNote"] != true {
            // An older Ghostex on its computer keeps only the ticks, so both go as words.
            command[AS_WORDS] = json!(true);
        }
        if !words.is_empty() || write == InboxWrite::Comment {
            command["text"] = json!(words);
        }
        if !picks.is_empty() {
            command["picks"] = json!(picks);
        }
        self.run_view.drafts.remove(&(on.0.clone(), write));
        self.run_view.reply = None;
        self.run_answer(on, InboxMark::Answered, said, command, cx);
    }

    /// The words of the reply (or the comment, as `write` says) to `on` that nobody got. What was
    /// ticked with them is ticked again, unless something else was ticked since.
    fn take_unsent_reply(
        &mut self,
        on: &InboxStepId,
        write: InboxWrite,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let unsent = (self.app.upgrade())
            .and_then(|app| app.update(cx, |app, _| app.take_unsent_inbox_reply(on, write)))?;
        let item = self.run(cx).and_then(|run| self.run_item(&run));
        let restores = !unsent.picks.is_empty() && self.run_view.ticks.is_empty();
        if let Some((_, row)) = item.filter(|(own, _)| own == on && restores) {
            let choices = row["choices"].as_array().into_iter().flatten();
            self.run_view.ticks = (choices.enumerate())
                .filter(|(_, choice)| unsent.picks.iter().any(|pick| choice["label"] == **pick))
                .map(|(place, _)| place)
                .collect();
        }
        Some(unsent.words)
    }

    /// The answers ticked on `row`, in the order it shows them.
    fn run_picks(&self, row: &Value) -> Vec<String> {
        (self.run_view.ticks.iter())
            .filter_map(|place| row["choices"].get(*place))
            .map(|choice| text(choice, "label").to_string())
            .collect()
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
        // Everything typed in the private field is the secret's. Escape gives the keys back, and
        // closes a card that floats alone.
        if self.secret_has_keyboard(window, cx) {
            if keys.key == "escape" && plain {
                if self.run_floats(cx) {
                    self.stop_run(cx);
                    return true;
                }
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
            self.leave_past_preview(cx, |this, cx| {
                if !this.leave_full_page(cx) {
                    this.stop_run(cx);
                }
            });
            return true;
        }
        // A key held down goes through nothing on its own.
        if event.is_held {
            return false;
        }
        if bound("catchUpFullPage", keys) && self.run_shows_page(run) && !self.run_floats(cx) {
            self.toggle_full_page(cx);
            return true;
        }
        let on_page = self.focus.is_focused(window)
            || (self.row_focus.borrow().values()).any(|row| row.is_focused(window));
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
                let goes_on = number == Some(1) && self.run_goes_on(run, cx).is_some();
                if goes_on || (keys.key == "enter" && plain && on_page) {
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
        if run.looking() {
            let plain_enter = keys.key == "enter" && on_page && !keys.modifiers.modified();
            let entry = run.step().map(|step| step.entry);
            if bound("catchUpRead", keys)
                && let Some(entry) = entry
                && self.run_restores(run, entry, cx).is_ok()
            {
                self.restore_run_item(entry.key.clone(), cx);
            } else if bound("catchUpRead", keys) || bound("catchUpLater", keys) || plain_enter {
                self.run_step(cx, InboxRun::look_back);
            } else {
                return false;
            }
            return true;
        }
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
        if bound("catchUpLater", keys) && !self.run_floats(cx) {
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
        if bound("catchUpReply", keys) && secret::takes_reply(&row) {
            self.press_run_reply(&on, &row, window, cx);
            return true;
        }
        let link = text(&row["link"], "url");
        if bound("catchUpOpenLink", keys) && !link.is_empty() {
            cx.open_url(link);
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
            return self.pick_run_answer(on, &row, place, window, cx);
        }
        // Last: a key someone gave one of the others before this one came keeps its job.
        let open = super::sender::open_of(&row);
        if bound("inboxOpenChat", keys)
            && open.is_object()
            && let Some(entry) = run.step().map(|step| step.entry)
            && let Some(session) = run.session(entry)
        {
            let key = entry.key.clone();
            self.with_app(cx, move |app, cx| {
                app.open_inbox_sender(session, open, Some(key), false, cx)
            });
            return true;
        }
        if keys.key == "enter" && on_page && !self.run_view.ticks.is_empty() {
            self.run_send_reply(cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if row["choices"].get(place).is_some() {
            if !self.run_view.ticks.remove(&place) {
                self.run_view.ticks.insert(place);
            }
            cx.notify();
            return true;
        }
        let answers = bar::run_item_answers(row);
        if (answers.get(place)).is_some_and(|answer| answer["comment"].is_object()) {
            if !self.too_soon() {
                self.open_run_reply(&on, InboxWrite::Comment, window, cx);
            }
            return true;
        }
        let Some(answer) = (answers.get(place)).filter(|answer| answer["command"].is_object())
        else {
            return false;
        };
        let label = text(answer, "label").to_string();
        let mut command = answer["command"].clone();
        // What stands in the reply box goes with the answer, as the note beside it.
        let comments =
            (self.run_view.reply.as_ref()).is_some_and(|reply| reply.write == InboxWrite::Comment);
        let note = match comments {
            true => String::new(),
            false => self.run_reply_words(cx),
        };
        if !note.is_empty() {
            if answer["takesNote"] == true {
                command["note"] = json!(note);
            } else if answers_question(row, answer) && row["reply"]["command"].is_object() {
                // An older Ghostex on its computer keeps only the answer, so both go as words.
                command = row["reply"]["command"].clone();
                command["text"] = json!(note);
                command["picks"] = json!([label]);
                command[AS_WORDS] = json!(true);
            } else {
                // An Approve or Allow takes no words, and they may say what has to come first.
                if !self.too_soon() {
                    let words = format!(
                        "\u{201c}{label}\u{201d} can't take your reply along. Send the reply instead, or clear it and press again."
                    );
                    self.with_app(cx, move |app, cx| {
                        app.dispatch_gpui_app_modal_toast("warning", "Nothing sent yet", &words, cx)
                    });
                }
                return true;
            }
            // Gone with the answer: an Undo gives back what was sent, not a draft of it.
            if !self.too_soon() {
                let draft = (on.0.clone(), InboxWrite::Reply);
                self.run_view.drafts.remove(&draft);
                self.run_view.reply = None;
            }
        }
        if answer["opensChat"] == true && !self.too_soon() {
            self.with_app(cx, move |app, cx| {
                app.inbox_run_answer_in_chat(&on, &label, command, cx)
            });
            return true;
        }
        let (mark, said) = if answer["approves"] == true {
            (InboxMark::Approved, "Approved".to_string())
        } else if answer["sees"] == true {
            (InboxMark::Read, "Seen".to_string())
        } else if answer["queues"] == true {
            (InboxMark::Answered, crate::app::gx_store::queued_in(row))
        } else {
            (InboxMark::Answered, format!("Sent: {label}"))
        };
        self.run_answer(on, mark, said, command, cx);
        true
    }

    /// How much finished work the end of the main Catch up offers, once nothing else is left.
    fn finished_after(&self, run: &InboxRun, cx: &gpui::App) -> usize {
        match run.kind == InboxRunKind::Main && run.rest() == 0 {
            true => self.list(cx).finished(),
            false => 0,
        }
    }

    /// What the end offers over its Done: on to what is left, or to what finished.
    fn run_goes_on(&self, run: &InboxRun, cx: &gpui::App) -> Option<&'static str> {
        if run.waits_folded() {
            Some("Open what you folded")
        } else if run.passed_over() {
            Some("Start from the top")
        } else if run.rest() > 0 {
            Some("Go on")
        } else {
            (self.finished_after(run, cx) > 0).then_some(LOOK_AT_FINISHED)
        }
    }

    /// The end's own button: on to what is left, to what finished, or back to the list.
    fn leave_run_end(&mut self, run: &InboxRun, cx: &mut Context<Self>) {
        if run.rest() > 0 {
            self.run_step(cx, InboxRun::go_on);
        } else if self.finished_after(run, cx) > 0 {
            self.with_app(cx, |app, cx| {
                app.start_inbox_run(InboxRunKind::Finished, None, cx)
            });
        } else {
            self.stop_run(cx);
        }
    }
}

/// Whether `answer` answers what `row` asks, and does not allow, queue or open something.
fn answers_question(row: &Value, answer: &Value) -> bool {
    let command = &answer["command"];
    let asked = match text(command, "type") {
        "coordinatorBoardAnswer" | "inlineAnswer" => true,
        "answer" => command["answer"]["kind"] == "question",
        _ => false,
    };
    asked
        && text(row, "kind") != "approval"
        && ["approves", "sees", "queues", "opensChat"]
            .iter()
            .all(|own| answer[*own] != true)
}

/// What an item is called in the line over it.
fn kind_label(row: &Value) -> &'static str {
    match InboxPart::of(row) {
        InboxPart::Review => "Review",
        InboxPart::Suggestion => "Suggestion",
        InboxPart::Finished => "Finished",
        InboxPart::Page => "Live page",
        InboxPart::Quick => match text(row, "kind") {
            "secret" => "Secret request",
            "approval" => "Approval",
            "todo" => "To-do",
            "blocked" => "Blocked",
            "wait" => "Waiting",
            _ => "Question",
        },
    }
}
