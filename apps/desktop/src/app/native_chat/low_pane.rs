//! What stands over the chat box in a pane too low for all of it. The box keeps its place and its
//! height. The Inbox gives way first, down to its bar (work_cards/dock.rs), then the cards around
//! it scroll in what is left. The layout alone decides it (composer_host.rs gives the whole stack
//! no more than the pane has), so it follows a dragged divider, a growing box and the zoom in the
//! same frame.
//!
//! Under about 235 points the activity line, the Inbox's bar and the box do not fit together either. Then the box goes
//! without its row of pills until they do, so the bar can still be read and pressed.

use super::{appearance::ChatAppearance, state::NativeChatView};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, div, px,
};
use std::cell::Cell;
use std::rc::Rc;

/// How much sooner the Inbox gives up its height than the cards around it: all of it first.
pub(super) const INBOX_GIVES_WAY: f32 = 1_000_000.0;

/// A run of cards over the chat box.
#[derive(Clone, Default)]
pub(super) struct CardRun {
    scroll: ScrollHandle,
    /// The cards are taller than the room they got.
    cut: Rc<Cell<bool>>,
}

impl CardRun {
    /// `cards` as they are, or scrolled where the pane is too low for them. They are clipped only
    /// then: a focus ring reaches past its card.
    pub(super) fn around(
        &self,
        id: &'static str,
        cards: Vec<AnyElement>,
        gap: f32,
        redraw: impl Fn(&mut gpui::App) + 'static,
    ) -> Option<AnyElement> {
        if cards.is_empty() {
            self.cut.set(false);
            return None;
        }
        let run = div().id(id).w_full().min_w_0().min_h_0().flex().flex_col();
        let run = match self.cut.get() {
            true => run.overflow_y_scroll().track_scroll(&self.scroll),
            false => run,
        };
        let room = Rc::new(Cell::new(0.0));
        let natural = room.clone();
        let cut = self.cut.clone();
        let redraw = Rc::new(redraw);
        Some(
            run.relative()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(px(gap))
                        .children(cards)
                        .child(
                            gpui::canvas(
                                move |bounds, _, _| natural.set(bounds.size.height.as_f32()),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        ),
                )
                .child(
                    gpui::canvas(
                        move |bounds, _, cx| {
                            let now = room.get() - bounds.size.height.as_f32() > 0.5;
                            if cut.replace(now) != now {
                                let redraw = redraw.clone();
                                cx.defer(move |cx| redraw(cx));
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .into_any_element(),
        )
    }
}

/// Where the stack over the chat box may begin, and whether the box goes without its row of pills
/// for the Inbox's bar.
#[derive(Clone, Default)]
pub(super) struct StackRoom {
    top: Rc<Cell<f32>>,
    without_pills: Rc<Cell<bool>>,
}

impl StackRoom {
    pub(super) fn without_pills(&self) -> bool {
        self.without_pills.get()
    }

    /// The box is as it was when the chat was last on screen.
    pub(super) fn keep_without_pills(&self, without: bool) {
        self.without_pills.set(without);
    }

    /// Goes into the transcript's stage, which the stack is laid over: its top, under the `header`
    /// the rows pass beneath.
    pub(super) fn measure(&self, header: f32) -> AnyElement {
        let top = self.top.clone();
        gpui::canvas(
            move |bounds, _, _| top.set(bounds.top().as_f32() + header),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

impl NativeChatView {
    /// Looks after each layout of the stack whether the Inbox's bar (and a line above it)
    /// is whole, and draws it again
    /// without the row of pills, or with it, when that changed. `dock` says there is an Inbox.
    pub(super) fn watch_stack_room(
        &self,
        dock: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let room = self.stack_room.clone();
        let inbox = self.board.dock_bounds.clone();
        let bar = (super::work_cards::DOCK_BAR_HEIGHT + 3.0) * p.scale;
        let line = match self.computer_row_while_inbox_shut() {
            Some(_) => super::working_card::COMPUTER_LINE_ROOM * p.scale,
            None => 0.0,
        };
        let pills = super::pills_strip::STRIP_HEIGHT * p.scale + 1.0;
        let chat = cx.weak_entity();
        gpui::canvas(
            move |_, _, cx| {
                let without = room.without_pills.get();
                let inbox = inbox.get();
                let above = inbox.top().as_f32() - line - room.top.get();
                let now = dock
                    && match without {
                        false => above < -0.5,
                        // What the pills would take again.
                        true => above + (inbox.size.height.as_f32() - bar).max(0.0) < pills,
                    };
                if room.without_pills.replace(now) != now {
                    let chat = chat.clone();
                    cx.defer(move |cx| {
                        let _ = chat.update(cx, |chat, cx| chat.notify_composer(cx));
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}
