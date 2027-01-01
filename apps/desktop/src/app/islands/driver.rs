//! When to draw: once per display refresh while something moves, and not at all otherwise.

use std::time::{Duration, Instant};

use gpui::{Context, Window};

use super::body::Body;
use super::stage::{CameToRest, IslandsStage, SlideEnded};

pub(super) struct Driver {
    start: Instant,
    /// The time things are drawn for: display refreshes apart, whatever moment the frame's work
    /// happened to begin at.
    clock: f64,
    /// A frame is asked for.
    asked: bool,
    pub(super) moving: bool,
    /// The islands were drawn since they came to rest, so where they were last drawn is where they are.
    pub(super) drawn_at_rest: bool,
}

impl Driver {
    pub(super) fn new() -> Self {
        Self {
            start: Instant::now(),
            clock: 0.0,
            asked: false,
            moving: false,
            drawn_at_rest: true,
        }
    }

    /// When the fingers did what is being handled now.
    pub(super) fn scrolled_at(&self) -> f64 {
        self.start.elapsed().as_secs_f64() - crate::cef::current_scroll_age()
    }

    fn advance(&mut self, refresh: f64) {
        let real = self.start.elapsed().as_secs_f64();
        self.clock = crate::app::panel_motion::even_time(self.clock, real, refresh);
    }
}

impl IslandsStage {
    /// Before something starts to move: the time that passed at rest is not part of its way.
    pub(super) fn catch_up(&mut self) {
        if !self.driver.moving {
            self.driver.clock = self.driver.start.elapsed().as_secs_f64();
            self.scene.tick(self.driver.clock);
        }
    }

    /// Asks for a frame at the next display refresh.
    pub(super) fn wake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.driver.moving = true;
        self.driver.drawn_at_rest = false;
        if !std::mem::replace(&mut self.driver.asked, true) {
            let stage = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                let _ = stage.update(cx, |stage, cx| stage.tick(window, cx));
            });
        }
    }

    /// The same where the window is not at hand: drawing the stage asks for the frame.
    pub(super) fn nudge(&mut self, cx: &mut Context<Self>) {
        // With motion off the next frame has everything in its place already. It used to have the
        // chats' new lines in the old cards.
        if self.scene.reduce_motion {
            self.scene.tick(self.driver.clock);
        }
        self.driver.moving = true;
        self.driver.drawn_at_rest = false;
        cx.notify();
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.driver.asked = false;
        let refresh = window
            .refresh_interval(cx)
            .map_or(1.0 / 120.0, |refresh| refresh.as_secs_f64());
        self.driver.advance(refresh);
        if self.scene.dragging() {
            self.note_tab_spots();
        }
        self.swipe_waits_for_page();
        self.driver.moving = self.scene.tick(self.driver.clock);
        if self.driver.moving {
            self.wake(window, cx);
        } else {
            self.wait(cx);
            let stage = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = stage.update(cx, |stage, cx| stage.came_to_rest(cx));
            });
        }
        self.hush_while_sliding(cx);
        self.tell_the_pictured(cx);
        self.hold_sizes_while_busy(cx);
        self.tell_when_still(cx);
        self.announce(cx);
        cx.notify();
    }

    /// This frame's picture is on screen: what the app opens over an island finds it in its place.
    fn came_to_rest(&mut self, cx: &mut Context<Self>) {
        if !self.driver.moving && !std::mem::replace(&mut self.driver.drawn_at_rest, true) {
            cx.emit(CameToRest);
        }
    }

    pub(super) fn at_rest(&self) -> bool {
        self.driver.drawn_at_rest && !self.scene.under_way()
    }

    /// Nothing moves, but the name of the lane that came into view goes away by itself.
    fn wait(&mut self, cx: &mut Context<Self>) {
        self.let_closed_pages_go();
        self.due = self.scene.wakes_in().map(|wait| {
            let timer = cx
                .background_executor()
                .timer(Duration::from_secs_f64(wait));
            cx.spawn(async move |stage, cx| {
                timer.await;
                let _ = stage.update(cx, |stage, cx| stage.nudge(cx));
            })
        });
    }

    /// The chats' menus and dialogs go while they slide (`Body::hush`).
    fn hush_while_sliding(&mut self, cx: &mut Context<Self>) {
        let sliding = self.scene.sliding();
        if sliding != self.hushed {
            self.hushed = sliding;
            for body in self.bodies() {
                body.hush(sliding, cx);
            }
        }
    }

    /// The chats go on saying what changes while the overview shows pictures of them
    /// (`Body::set_pictured`).
    fn tell_the_pictured(&mut self, cx: &mut Context<Self>) {
        let pictured = self.scene.in_overview();
        if pictured != self.pictured {
            self.pictured = pictured;
            for body in self.bodies() {
                body.set_pictured(pictured, cx);
            }
        }
    }

    /// The app puts off what it can while the islands move, and hears when they stop.
    fn tell_when_still(&mut self, cx: &mut Context<Self>) {
        let under_way = self.scene.under_way();
        if !under_way && self.scene.leave_others() {
            self.note_change();
        }
        if std::mem::replace(&mut self.under_way, under_way) && !under_way {
            cx.emit(SlideEnded);
        }
    }

    /// The terminals take the size they ended up with once nothing slides and no gap is held.
    fn hold_sizes_while_busy(&mut self, cx: &mut Context<Self>) {
        let busy = self.scene.sliding() || self.scene.resizing();
        if self.busy.replace(busy) != busy {
            for body in self.bodies() {
                if let Body::Terminal(pane) = body {
                    pane.update(cx, |_, cx| cx.notify());
                }
            }
        }
    }

    fn bodies(&self) -> Vec<Body> {
        let frame = self.scene.frame();
        let sessions = self.sessions(&frame);
        sessions.filter_map(|(_, face)| face.body.clone()).collect()
    }
}
