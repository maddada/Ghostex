//! Scrolling a list so what the user just opened in it shows: the Inbox above the chat box, Catch
//! up's list and the sidebar. The chat's transcript has the same rule in its own list
//! (app/native_chat/disclosure_reveal.rs, which shares [`reveal_distance`]).
//!
//! CDXC:Lists 2026-12-28 DECISION:
//! User, of the Inbox's Recent opening below its last visible line: "if the thing I'm clicking on in the inbox is close to the end of the screen, then when I click it should scroll down a little bit so I can see it [...] Same also for the sessions in the sidebar." After a click or key opens something, the list glides just far enough to show its end, and never so far that the clicked row leaves the top. Nothing moves when it already fits, when something closes, or when something opens by itself; scrolling by hand wins at once; Reduce Motion jumps instead of gliding.
//!
//! What opens lies right under the clicked row, so its end is that row's bottom plus what the list's
//! content grew since the press. That holds for a fold that eases open, rows that arrive a moment
//! later and a heading with any number of rows, and needs nothing from the rows themselves.

use gpui::{
    AnyElement, App, Bounds, IntoElement as _, MouseDownEvent, MouseUpEvent, Pixels, Point,
    ScrollHandle, Styled as _, Window, canvas, px,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use web_time::Instant;

/// How long a press waits for its rows, and how long after the content last grew it is done.
const WAITS: Duration = Duration::from_millis(1000);
const SETTLES: Duration = Duration::from_millis(300);
/// Content that never stops growing does not hold the list.
const LONGEST: Duration = Duration::from_millis(2500);
/// The glide covers about two thirds of what is left in this time.
const GLIDE_SECONDS: f32 = 0.06;
/// Room kept under the end of what opened, and half the height of a row that was not marked.
pub(crate) const MARGIN: f32 = 6.0;
const HALF_ROW: f32 = 14.0;

/// How far to scroll down so an opened body's end shows above the visible bottom. `view_top` and
/// `view_bottom` bound what the user sees (window pixels), `top` is the opened part's top and `end`
/// its bottom as last painted, and `room` how much must stay visible above `top`: the header's
/// height when `top` is the body under it, 0 when `top` is the header itself. Never negative:
/// content already in view never moves, and a header already at the top stops it.
pub(crate) fn reveal_distance(
    view_top: f32,
    view_bottom: f32,
    top: f32,
    end: f32,
    room: f32,
) -> f32 {
    let hidden = end - view_bottom;
    if hidden <= 0.0 {
        return 0.0;
    }
    let spare = (top - room - view_top).max(0.0);
    hidden.min(spare)
}

/// One list's; clones are the same list's.
#[derive(Clone, Default)]
pub(crate) struct OpenedIntoView(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    /// The rows marked in the frame being drawn, and in the last one.
    marking: Vec<Bounds<Pixels>>,
    rows: Vec<Bounds<Pixels>>,
    /// Where the button went down, until it is up again.
    pointer: Option<Point<Pixels>>,
    /// The content's end, from its top.
    end: f32,
    /// The same end in the window, as last drawn.
    end_in_window: Pixels,
    press: Option<Press>,
}

struct Press {
    /// The clicked row, from the content's top.
    top: f32,
    bottom: f32,
    /// Kept free above the row, for a heading pinned to the list's top.
    inset: f32,
    /// The content's end when it was pressed.
    end: f32,
    at: Instant,
    grew: Option<Instant>,
    drawn: Instant,
}

impl OpenedIntoView {
    /// Goes into a row that opens (one that is `relative`), so its own top is what stays in view.
    pub(crate) fn row(&self) -> AnyElement {
        let state = self.0.clone();
        canvas(
            move |bounds, _, _| state.borrow_mut().marking.push(bounds),
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// The user's click or key opened or shut something in the list `scroll` tracks. `focused` is
    /// the row a key was pressed on, or the one under the pointer; without it a click finds a
    /// marked one. `inset` is what a heading pinned to the list's top covers, which a marked row
    /// (a heading itself) does not need.
    pub(crate) fn pressed(
        &self,
        scroll: &ScrollHandle,
        focused: Option<Bounds<Pixels>>,
        inset: f32,
    ) {
        let mut state = self.0.borrow_mut();
        state.press = None;
        let list = scroll.bounds();
        let edges = |row: Bounds<Pixels>| (row.top().as_f32(), row.bottom().as_f32());
        let (row, inset) = match state.pointer {
            Some(at) if !list.contains(&at) => return,
            Some(at) => match state.rows.iter().find(|row| row.contains(&at)) {
                Some(row) => (edges(*row), 0.0),
                None => {
                    let row = focused.filter(|row| row.contains(&at)).map(edges);
                    let at = at.y.as_f32();
                    (row.unwrap_or((at - HALF_ROW, at + HALF_ROW)), inset)
                }
            },
            None => match focused {
                Some(row) => (edges(row), inset),
                None => return,
            },
        };
        let content = list.top().as_f32() + scroll.offset().y.as_f32();
        state.arm(row.0 - content, row.1 - content, inset);
    }

    /// [`Self::pressed`] for a button outside the list, whose rows go at the list's end.
    pub(crate) fn pressed_for_end(&self) {
        let mut state = self.0.borrow_mut();
        let end = state.end;
        state.arm(end, end, 0.0);
    }

    /// Where the button is down.
    pub(crate) fn pointer(&self) -> Option<Point<Pixels>> {
        self.0.borrow().pointer
    }

    /// The user scrolls the list by hand.
    pub(crate) fn scrolled_by_hand(&self) {
        self.0.borrow_mut().press = None;
    }

    /// The list is being scrolled to what was opened.
    pub(crate) fn following(&self) -> bool {
        let state = self.0.borrow();
        state
            .press
            .as_ref()
            .is_some_and(|press| press.grew.is_some())
    }

    /// Where [`Self::content_end`] was last drawn, in the window.
    pub(crate) fn end_in_window(&self) -> Pixels {
        self.0.borrow().end_in_window
    }

    /// Goes at the end of the list's content, and scrolls it as the content grows.
    pub(crate) fn content_end(&self, scroll: &ScrollHandle) -> AnyElement {
        let (state, pointer) = (self.0.clone(), self.0.clone());
        let (scroll, list) = (scroll.clone(), scroll.clone());
        canvas(
            move |bounds, window, cx| {
                let mut state = state.borrow_mut();
                state.end_in_window = bounds.top();
                state.step(bounds.top().as_f32(), &scroll, window, cx)
            },
            move |_, _, window, _| {
                let up = pointer.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                    if phase.capture() {
                        let mut state = pointer.borrow_mut();
                        state.pointer = Some(event.position);
                        // The scrollbar beside the list too.
                        if list.bounds().contains(&event.position) {
                            state.press = None;
                        }
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() {
                        // The click this ends is still to be heard.
                        let up = up.clone();
                        cx.defer(move |_| up.borrow_mut().pointer = None);
                    }
                });
            },
        )
        .w_full()
        .h(px(0.0))
        .flex_shrink_0()
        .into_any_element()
    }
}

impl State {
    fn arm(&mut self, top: f32, bottom: f32, inset: f32) {
        let now = Instant::now();
        self.press = Some(Press {
            top,
            bottom,
            inset,
            end: self.end,
            at: now,
            grew: None,
            drawn: now,
        });
    }

    fn step(&mut self, end: f32, scroll: &ScrollHandle, window: &mut Window, cx: &mut App) {
        self.rows = std::mem::take(&mut self.marking);
        let list = scroll.bounds();
        let (view_top, view_bottom) = (list.top().as_f32(), list.bottom().as_f32());
        let offset = scroll.offset();
        let content = view_top + offset.y.as_f32();
        let end = end - content;
        let grows = (end - self.end).abs() > 0.5;
        self.end = end;
        let Some(press) = &mut self.press else {
            return;
        };
        let now = Instant::now();
        let passed = (now - press.drawn).as_secs_f32().min(0.05);
        press.drawn = now;
        let grown = end - press.end;
        if grown < -0.5 {
            // It closed.
            self.press = None;
            return;
        }
        if grows && grown > 0.5 {
            press.grew = Some(now);
        }
        let distance = match grown > 0.5 {
            true => reveal_distance(
                view_top + press.inset,
                view_bottom,
                content + press.top,
                content + press.bottom + grown + MARGIN,
                0.0,
            ),
            false => 0.0,
        };
        // The list cannot go past its end.
        let distance = distance.min((scroll.max_offset().y + offset.y).as_f32());
        if distance > 0.5 {
            let by = match cx.reduce_motion() {
                true => distance,
                false => (distance * (1.0 - (-passed / GLIDE_SECONDS).exp())).max(0.5),
            };
            scroll.set_offset(Point::new(offset.x, offset.y - px(by)));
        }
        let waited = match press.grew {
            Some(grew) => distance <= 0.5 && now - grew > SETTLES,
            None => now - press.at > WAITS,
        };
        if waited || now - press.at > LONGEST {
            self.press = None;
        } else {
            window.request_animation_frame();
        }
    }
}
