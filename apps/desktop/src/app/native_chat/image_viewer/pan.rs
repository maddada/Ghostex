//! How a picture opened large is zoomed, moved and closed: the one behaviour of the chat's viewer
//! and the Files view's (`native_docs/picture_viewer.rs`).

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, DispatchPhase, InteractiveElement as _,
    IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, PinchEvent, Pixels, Point, ScrollDelta, ScrollEvent, Size, Styled as _,
    canvas, div, point, px, size,
};
use std::time::Duration;
use web_time::Instant;

use super::gallery::{STRIP_ROOM, over_strip};
use super::render::{FIT_HEIGHT, fitted_size};

/// How far a press travels before it is a drag instead of a click.
const DRAG_THRESHOLD: f32 = 4.0;
/// The largest zoom, as times the picture's own size.
const MAX_ZOOM: f32 = 20.0;
/// Presses of Enter between the fitted size and the picture's own pixels.
const KEY_STEPS: i32 = 3;
/// What those presses enlarge a picture by that nothing here can measure.
const UNMEASURED_STEP: f32 = 1.5;
/// A press this soon after the viewer opened is the second half of a double click on the picture's
/// thumbnail.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// How far a sideways swipe or drag goes for the next picture.
const SWIPE: f32 = 60.0;
/// Wheel events this close together are one gesture: a swipe goes one picture on, however long it
/// rolls out.
const GESTURE: Duration = Duration::from_millis(150);
/// The next picture comes in from its side.
const ENTER: Duration = Duration::from_millis(160);
const ENTER_FROM: f32 = 80.0;

struct Gesture {
    last: Instant,
    sideways: bool,
    gone: f32,
    done: bool,
}

struct Press {
    start: Point<Pixels>,
    /// The picture's offset when the press began: a drag moves it by the pointer's travel.
    offset: Point<Pixels>,
    panning: bool,
}

/**
 * The picture on its stage: how far it is zoomed in, where it lies and the press on it.
 *
 * CDXC:SessionChat 2026-12-30 DECISION:
 * User: "please i dont like that when im in image preview i often click outside the image to exit it and it zooms into it instead can we please make clicking anywhere close it and make zooming use scrollbar instead? i think better and make it be able to zoom alot and drag around please". One click anywhere closes the preview, on the picture too, the mouse wheel or a pinch zooms around the pointer up to `MAX_ZOOM` times the picture's own size, and dragging moves the picture without closing it. Supersedes the 2026-09-27 decision that a click steps the zoom.
 * SEE-ALSO: apps/desktop/src/app/window/visual_page_modal/page_script.js (the same viewer in a Live page), apps/mobile/app/src/chat/native/cards/ImageViewer.tsx.
 */
pub(crate) struct PictureStage {
    /// Times the fitted size; 1 is fitted.
    zoom: f32,
    /// From the stage's middle to the picture's.
    offset: Point<Pixels>,
    press: Option<Press>,
    gesture: Option<Gesture>,
    /// How far a drag has taken the fitted picture sideways.
    slide: Pixels,
    /// The side the shown picture came in from (-1 left, 1 right), and which time that was.
    enter: (isize, u64),
    /// The picture's place among those the viewer opened on.
    index: usize,
    count: usize,
    opened: Instant,
    /// As last drawn.
    stage: Size<Pixels>,
    fitted: Size<Pixels>,
    /// The picture's own width, when it is known.
    natural_width: Option<f32>,
}

impl Default for PictureStage {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: Point::default(),
            press: None,
            gesture: None,
            slide: px(0.0),
            enter: (0, 0),
            index: 0,
            count: 1,
            opened: Instant::now(),
            stage: Size::default(),
            fitted: Size::default(),
            natural_width: None,
        }
    }
}

impl PictureStage {
    /// Back to the fitted size, in the middle.
    pub(crate) fn reset(&mut self) {
        self.zoom = 1.0;
        self.offset = Point::default();
        self.press = None;
        self.slide = px(0.0);
    }

    /// Which picture of how many this is: with more than one, a sideways swipe or drag goes on to
    /// the next and the bottom is left to the small ones (gallery.rs).
    pub(crate) fn among(&mut self, index: usize, count: usize) {
        self.index = index;
        self.count = count;
    }

    /// The picture on that side, when there is one.
    fn beside(&self, delta: isize) -> Option<usize> {
        self.index
            .checked_add_signed(delta)
            .filter(|to| *to < self.count)
    }

    fn enters(&mut self, delta: isize) -> Option<usize> {
        let to = self.beside(delta)?;
        self.enter = (delta, self.enter.1 + 1);
        Some(to)
    }

    /// Takes a sideways gesture: whether the event was one's, and the picture it goes to.
    /// Sideways or up and down is settled by how it starts, so a swipe never zooms a little.
    fn swipe(&mut self, across: f32, down: f32) -> (bool, Option<usize>) {
        let now = Instant::now();
        let running =
            (self.gesture.take()).filter(|gesture| now.duration_since(gesture.last) <= GESTURE);
        let mut gesture = running.unwrap_or(Gesture {
            last: now,
            sideways: across.abs() > down.abs(),
            gone: 0.0,
            done: false,
        });
        gesture.last = now;
        gesture.gone += across;
        let sideways = gesture.sideways;
        let goes = sideways
            && !gesture.done
            && !self.zoomed()
            && self.press.is_none()
            && gesture.gone.abs() >= SWIPE;
        gesture.done |= goes;
        // The fingers push the picture away: to the left brings the next one.
        let delta = if gesture.gone < 0.0 { 1 } else { -1 };
        self.gesture = Some(gesture);
        (sideways, goes.then(|| self.enters(delta)).flatten())
    }

    pub(crate) fn zoomed(&self) -> bool {
        self.zoom > 1.001
    }

    fn max_zoom(&self) -> f32 {
        match self.natural_width {
            Some(natural) => (MAX_ZOOM * natural / f32::from(self.fitted.width).max(1.0)).max(1.0),
            None => MAX_ZOOM,
        }
    }

    fn painted(&self) -> Size<Pixels> {
        size(
            self.fitted.width * self.zoom,
            self.fitted.height * self.zoom,
        )
    }

    /// Keeps the picture over the stage: an edge never comes further in than the stage's own, and
    /// a side with room to spare stays in the middle.
    fn hold(&mut self) {
        let painted = self.painted();
        let within = |offset: Pixels, painted: Pixels, stage: Pixels| {
            let reach = ((painted - stage) / 2.0).max(px(0.0));
            offset.clamp(-reach, reach)
        };
        self.offset = point(
            within(self.offset.x, painted.width, self.stage.width),
            within(self.offset.y, painted.height, self.stage.height),
        );
    }

    /// Zooms to `zoom`, keeping the spot of the picture under `at` there.
    fn zoom_to(&mut self, zoom: f32, at: Point<Pixels>) {
        // Zoomed in the middle of a sideways drag, the picture is moved instead.
        self.slide = px(0.0);
        let zoom = zoom.clamp(1.0, self.max_zoom());
        let painted = self.painted();
        let axis = |at: Pixels, stage: Pixels, offset: Pixels, painted: Pixels| {
            let from_middle = at - stage / 2.0;
            let spot = (from_middle - offset).clamp(-painted / 2.0, painted / 2.0);
            offset + spot - spot * (zoom / self.zoom)
        };
        self.offset = point(
            axis(at.x, self.stage.width, self.offset.x, painted.width),
            axis(at.y, self.stage.height, self.offset.y, painted.height),
        );
        self.zoom = zoom;
        self.hold();
    }

    /// Enter: one step up to the picture's own pixels, then back to fitted.
    pub(crate) fn step(&mut self) {
        let step = match self.natural_width {
            Some(natural) => {
                (natural / f32::from(self.fitted.width).max(1.0)).powf(1.0 / KEY_STEPS as f32)
            }
            None => UNMEASURED_STEP,
        };
        let next = (1..=KEY_STEPS)
            .map(|level| step.powi(level))
            .find(|zoom| *zoom > self.zoom * 1.001);
        let middle = point(self.stage.width / 2.0, self.stage.height / 2.0);
        self.zoom_to(next.unwrap_or(1.0), middle);
    }

    fn drag(&mut self, event: &MouseMoveEvent) -> bool {
        let Some(press) = &mut self.press else {
            return false;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // Released somewhere this window never heard about.
            self.press = None;
            self.slide = px(0.0);
            return true;
        }
        let travel = event.position - press.start;
        if !press.panning && f32::from(travel.x).hypot(f32::from(travel.y)) < DRAG_THRESHOLD {
            return false;
        }
        press.panning = true;
        if self.zoomed() {
            let press = self.press.as_ref().map(|press| press.offset);
            self.offset = press.unwrap_or_default() + travel;
            self.hold();
        } else if self.count > 1 {
            // A fitted picture goes along sideways, to the next or previous one.
            let delta = if travel.x < px(0.0) { 1 } else { -1 };
            let gives = if self.beside(delta).is_some() {
                1.0
            } else {
                0.25
            };
            self.slide = travel.x * gives;
        }
        true
    }

    /// The picture on a stage of `stage` size, in the whole of which the wheel, a pinch and a drag
    /// work, a click calls `close` and a sideways swipe or drag `go` with the picture it leads to. What is drawn over it keeps its own presses by stopping them.
    /// `natural` is the picture's own size, when it is known; `picture` draws it into the size it
    /// is given.
    pub(crate) fn draw<T: 'static>(
        &mut self,
        stage: Size<Pixels>,
        natural: Option<Size<Pixels>>,
        picture: impl FnOnce(Size<Pixels>) -> AnyElement,
        of: fn(&mut T) -> &mut Self,
        go: fn(&mut T, usize, &mut Context<T>),
        close: fn(&mut T, &mut Context<T>),
        cx: &mut Context<T>,
    ) -> AnyElement {
        self.stage = stage;
        self.natural_width = natural.map(|natural| f32::from(natural.width));
        // The picture stays in the middle, so the room for the small ones is kept above it too.
        let mut room = stage;
        if self.count > 1 {
            let free = (stage.height - px(2.0 * STRIP_ROOM)).max(stage.height / 3.0);
            room.height = room.height.min(free / FIT_HEIGHT);
        }
        self.fitted = fitted_size(natural, room);
        self.zoom = self.zoom.clamp(1.0, self.max_zoom());
        self.hold();
        let painted = self.painted();
        let cursor = match (&self.press, self.zoomed()) {
            (_, false) => gpui::CursorStyle::Arrow,
            (Some(press), true) if press.panning => gpui::CursorStyle::ClosedHand,
            (_, true) => gpui::CursorStyle::OpenHand,
        };
        let dragging = (cursor == gpui::CursorStyle::ClosedHand).then_some(cursor);
        let view = cx.weak_entity();
        let count = self.count;
        // Heard in the whole window: a drag leaves the picture, and often the window. A canvas
        // registers no hitbox, so this takes no input from anything drawn over it.
        let listeners = canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                if let Some(cursor) = dragging {
                    window.set_window_cursor_style(cursor);
                }
                let moved = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moved.update(cx, |this, cx| {
                            if of(this).drag(event) {
                                cx.notify();
                            }
                        });
                    }
                });
                let released = view.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let _ = released.update(cx, |this, cx| {
                        let stage = of(this);
                        let slid = f32::from(std::mem::take(&mut stage.slide));
                        match stage.press.take() {
                            Some(press) if press.panning => {
                                let delta = if slid < 0.0 { 1 } else { -1 };
                                let to = (slid.abs() >= SWIPE).then(|| stage.enters(delta));
                                if let Some(to) = to.flatten() {
                                    go(this, to, cx);
                                }
                                cx.notify();
                            }
                            Some(_) => close(this, cx),
                            None => {}
                        }
                    });
                });
                let swiped = view.clone();
                let zoom = move |factor: f32, at: Point<Pixels>, cx: &mut gpui::App| {
                    let _ = view.update(cx, |this, cx| {
                        let stage = of(this);
                        stage.zoom_to(stage.zoom * factor, at);
                        // Zoomed while it is held: the drag goes on from here, and letting go is
                        // no click.
                        if let Some(press) = &mut stage.press {
                            press.start = at;
                            press.offset = stage.offset;
                            press.panning = true;
                        }
                        cx.notify();
                    });
                    cx.stop_propagation();
                };
                let wheel = zoom.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        // Over the small pictures the wheel scrolls their row.
                        if over_strip(event.position, window.viewport_size(), count) {
                            return;
                        }
                        let (across, down) = match event.delta {
                            ScrollDelta::Lines(lines) => (lines.x * 40.0, lines.y * 40.0),
                            ScrollDelta::Pixels(delta) => (delta.x.into(), delta.y.into()),
                        };
                        let sideways = swiped.update(cx, |this, cx| {
                            let (sideways, to) = of(this).swipe(across, down);
                            if let Some(to) = to {
                                go(this, to, cx);
                                cx.notify();
                            }
                            sideways
                        });
                        if sideways.unwrap_or(false) {
                            cx.stop_propagation();
                            return;
                        }
                        let factor = match event.delta {
                            ScrollDelta::Lines(lines) => 1.12_f32.powf(lines.y),
                            ScrollDelta::Pixels(delta) => (f32::from(delta.y) / 200.0).exp(),
                        };
                        wheel(factor.clamp(0.5, 2.0), event.position, cx);
                    }
                });
                window.on_mouse_event(move |event: &PinchEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        zoom((1.0 + event.delta).clamp(0.5, 2.0), event.position, cx);
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let (from, time) = self.enter;
        let shown = div().relative().size_full().child(picture(painted));
        let entered = if time == 0 || cx.reduce_motion() {
            shown.into_any_element()
        } else {
            shown
                .with_animation(
                    ("chat-image-enter", time),
                    Animation::new(ENTER).with_easing(gpui::ease_out_quint()),
                    move |shown, delta| {
                        shown
                            .left(px(from as f32 * ENTER_FROM * (1.0 - delta)))
                            .opacity(0.3 + 0.7 * delta)
                    },
                )
                .into_any_element()
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    let stage = of(this);
                    if stage.opened.elapsed() >= DOUBLE_CLICK {
                        stage.press = Some(Press {
                            start: event.position,
                            offset: stage.offset,
                            panning: false,
                        });
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .left((stage.width - painted.width) / 2.0 + self.offset.x + self.slide)
                    .top((stage.height - painted.height) / 2.0 + self.offset.y)
                    .w(painted.width)
                    .h(painted.height)
                    .child(entered),
            )
            .child(listeners)
            .into_any_element()
    }
}
