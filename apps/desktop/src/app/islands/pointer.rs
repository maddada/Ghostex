//! The pointer and the trackpad on the stage. The stage hears both before the chats under it, takes
//! what is the lanes' and leaves them the rest. In the overview a press on an island picks it up or,
//! let go in place, goes into it; names and buttons are elements of their own (`overview`).

use std::time::{Duration, Instant};

use ghostex_islands_core::{
    Action, DragSource, Edge, Hit, Phase, Point, Route, Scroll, Sideways, TileId,
};
use gpui::{
    App, Context, DispatchPhase, Entity, Hitbox, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PinchEvent, ScrollDelta, ScrollEvent, Subscription, TouchPhase, Window,
};

use super::stage::{CloseAsked, IslandsStage, on_stage};
use crate::GhostexGpuiApp;
use crate::app::swipe_keys::WHOLE_NOTCH;

/// What the pressed pointer is dragging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Held {
    Island,
    /// An island of the overview: let go where it was pressed, it is gone into.
    Zoomed(TileId),
    Gap(Edge),
}

/// What is held, until it is let go of or Escape puts it back.
pub(super) struct Hold {
    pub(super) what: Held,
    _escape: Subscription,
}

/// How far the strip goes for the points two fingers scroll. X11 has a touchpad scroll three lines
/// where a wheel turns one notch, which suits a long chat: the strip shot past every pane but the
/// last.
const FINGERS: f32 = if cfg!(target_os = "linux") {
    1.0 / 3.0
} else {
    1.0
};
/// Points per line of a mouse wheel.
const LINE: f32 = 48.0;
/// The pointer moving this long after the last of a pinch says its end got lost.
const PINCH_LOST: Duration = Duration::from_millis(250);

/// Listens for the frame being painted. `lid` is a hitbox over the whole stage, above the islands:
/// the pointer is on the stage when nothing else (a menu, a panel) covers it there.
pub(super) fn listen(stage: &Entity<IslandsStage>, lid: Hitbox, window: &mut Window) {
    let (entity, over) = (stage.clone(), lid.clone());
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let here = over.should_handle_scroll(window);
            let taken = entity.update(cx, |stage, cx| stage.scroll(event, here, window, cx));
            if taken {
                cx.stop_propagation();
            }
        }
    });
    let (entity, over) = (stage.clone(), lid.clone());
    window.on_mouse_event(move |event: &PinchEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture {
            let here = over.should_handle_scroll(window);
            if entity.update(cx, |stage, cx| stage.pinch(event, here, window, cx)) {
                cx.stop_propagation();
            }
        }
    });
    let (entity, over) = (stage.clone(), lid);
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && over.is_hovered(window) {
            // The strip keeps a press that brings an island forward, so the menu never hears it.
            if let Some(app) = entity.read(cx).app.upgrade() {
                app.update(cx, |app, cx| {
                    if app.native_sidebar.menu.is_some() {
                        app.dismiss_native_sidebar_menu_by_press(event.position, window, cx);
                    }
                });
            }
            let taken = entity.update(cx, |stage, cx| stage.press(event, window, cx));
            if taken {
                take(window, cx);
            }
        }
    });
    let entity = stage.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && entity.update(cx, |stage, cx| stage.drag(event, window, cx))
        {
            take(window, cx);
        }
    });
    let entity = stage.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && entity.update(cx, |stage, cx| match event.button {
                MouseButton::Left => stage.release(event.position, window, cx),
                MouseButton::Middle => stage.middle_release(event.position, cx),
                _ => false,
            })
        {
            take(window, cx);
        }
    });
}

fn take(window: &mut Window, cx: &mut App) {
    window.prevent_default();
    cx.stop_propagation();
}

impl GhostexGpuiApp {
    /// The strip while it is on screen: not in Classic, and not behind the Inbox.
    pub(crate) fn islands_strip(&self) -> Option<Entity<IslandsStage>> {
        self.islands
            .stage
            .clone()
            .filter(|_| self.islands_on() && !self.islands_covered())
    }

    /// Whether a swipe with the keys for it held (app/swipe_keys.rs) moves the strip from here:
    /// anywhere in the window, except over a menu or a panel that covers the strip.
    pub(crate) fn islands_can_be_swiped(
        &self,
        position: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.islands_strip().is_some_and(|stage| {
            let lid = stage.read(cx).lid.as_ref();
            match lid.filter(|lid| lid.bounds.contains(&position)) {
                Some(lid) => lid.should_handle_scroll(window),
                None => self.native_sidebar.menu.is_none(),
            }
        })
    }
}

impl IslandsStage {
    /// Returns whether the strip used it.
    fn scroll(
        &mut self,
        event: &ScrollEvent,
        here: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut phase = gesture_phase(event.touch_phase);
        match phase {
            Phase::Began => self.fingers_left = false,
            Phase::Ended => self.fingers_left = true,
            // Windows gives its coasting no name of its own: it is what follows the end. On Linux
            // that can be a trackpoint, which never says when it begins.
            Phase::Changed if cfg!(target_os = "windows") && self.fingers_left => {
                phase = Phase::Momentum;
            }
            _ => {}
        }
        let (dx, dy, notch) = match event.delta {
            ScrollDelta::Pixels(delta) => {
                (delta.x.as_f32() * FINGERS, delta.y.as_f32() * FINGERS, 0.0)
            }
            ScrollDelta::Lines(delta) => {
                phase = Phase::Wheel;
                let sideways = delta.x.abs() > delta.y.abs();
                let notch = crate::terminal_wheel::lines_per_notch(sideways) * WHOLE_NOTCH;
                (delta.x * LINE, delta.y * LINE, notch * LINE)
            }
        };
        // A swipe goes on when the pointer leaves the stage under it.
        if !here && !self.scene.swiping() {
            return false;
        }
        if self.scroll_tabs(event.position, (dx, dy), phase, cx) {
            return true;
        }
        self.catch_up();
        let keys = event.modifiers;
        let pos = on_stage(event.position, self.origin);
        let sideways = self.whose_swipe(pos, phase, window, cx);
        let route = self.scene.scroll(Scroll {
            pos,
            dx,
            dy,
            phase,
            shift: keys.shift,
            notch,
            always: false,
            sideways,
            at: self.driver.scrolled_at(),
        });
        // Where the system doesn't say the phases the page makes them itself (`PageScroll`), so it
        // hears of the coasting only once that is its own, and never has one without an end.
        let withheld =
            phase == Phase::Momentum && self.scene.waits_for_page() && !cfg!(target_os = "macos");
        if !withheld {
            self.swipe_went(route, phase);
        }
        let taken = route == Route::Taken || withheld;
        // Fingers that lift without a swipe send the strip they held on its way too.
        if taken || self.driver.moving || self.scene.gliding() {
            self.wake(window, cx);
        }
        taken
    }

    /// Two fingers while Flow's keys are held (app/swipe_keys.rs): the strip's from the first point
    /// to the last, whatever is under them and wherever in the window they are.
    pub(crate) fn keyed_swipe(
        &mut self,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let phase = gesture_phase(event.touch_phase);
        if phase == Phase::Momentum {
            return;
        }
        self.catch_up();
        self.asked = None;
        let delta = event.delta.pixel_delta(gpui::px(LINE));
        let fingers = if event.delta.precise() { FINGERS } else { 1.0 };
        self.scene.scroll(Scroll {
            pos: on_stage(event.position, self.origin),
            dx: delta.x.as_f32() * fingers,
            dy: delta.y.as_f32() * fingers,
            phase,
            shift: event.modifiers.shift,
            notch: 0.0,
            always: true,
            sideways: Sideways::Strip,
            at: self.driver.scrolled_at(),
        });
        self.wake(window, cx);
    }

    /// A notch of a mouse wheel while the keys are held: one island along the lane, or one lane on.
    pub(crate) fn keyed_step(
        &mut self,
        sideways: bool,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.catch_up();
        self.scene.step(sideways, on);
        self.wake(window, cx);
    }

    /// Returns whether the lanes used it. One that began here goes on when the pointer leaves.
    fn pinch(
        &mut self,
        event: &PinchEvent,
        here: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let phase = match event.phase {
            TouchPhase::Started => Phase::Began,
            TouchPhase::Ended => Phase::Ended,
            _ => Phase::Changed,
        };
        let begins = phase == Phase::Began && here && self.held.is_none();
        if !begins && !self.scene.pinching() {
            return false;
        }
        self.catch_up();
        let at = on_stage(event.position, self.origin);
        self.scene.pinch(at, event.delta, phase);
        self.pinched = (phase != Phase::Ended).then(Instant::now);
        self.wake(window, cx);
        true
    }

    /// Returns whether the press is the strip's alone.
    fn press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.catch_up();
        self.scene.finish_pinch();
        self.scene.stop_coasting();
        self.middle_pressed = None;
        if event.click_count == 1 {
            self.click_closed = false;
        }
        let at = on_stage(event.position, self.origin);
        let hit = self.scene.hit(at);
        let left = event.button == MouseButton::Left;
        match hit {
            // The window moves with it, and nothing has the keyboard any more.
            Hit::Nothing | Hit::Label(_) => {
                if left && self.scene.focused().is_some() {
                    self.scene.blur();
                    self.wake(window, cx);
                    self.announce(cx);
                }
                false
            }
            Hit::Row(lane) => {
                if left {
                    self.scene.press_row(lane);
                    self.wake(window, cx);
                }
                left
            }
            Hit::Island { tile, .. } if self.scene.in_overview() => {
                if left {
                    self.scene.drag_begin(DragSource::Tile(tile), at);
                    self.hold(Held::Zoomed(tile), window, cx);
                    self.wake(window, cx);
                } else if event.button == MouseButton::Right {
                    self.show_menu(DragSource::Tile(tile), event.position, window, cx);
                }
                true
            }
            Hit::Gap(edge) if left => {
                if event.click_count > 1 {
                    self.scene.resize_reset(edge);
                    self.note_change();
                } else {
                    self.scene.resize_begin(edge, at);
                    self.hold(Held::Gap(edge), window, cx);
                }
                self.wake(window, cx);
                true
            }
            Hit::Gap(_) => true,
            Hit::Island { tile, whole, .. } => {
                if event.button == MouseButton::Middle
                    && let Some(tab) = self.tab_at(tile, event.position)
                {
                    self.middle_closed_tab = Some(event.position);
                    // It closes, and its island doesn't come forward first. The tabs of one that is
                    // only partly in view hear nothing themselves, under its veil.
                    if !whole {
                        cx.emit(CloseAsked(Action::CloseTab(tile, tab)));
                    }
                    return !whole;
                }
                if event.button == MouseButton::Middle && self.middle_press(tile, whole, event) {
                    return true;
                }
                let focused = |stage: &Self| stage.scene.focused().map(|tile| tile.id);
                let before = focused(self);
                let whole = self.scene.press_island(tile);
                if !whole || focused(self) != before {
                    self.wake(window, cx);
                    self.announce(cx);
                }
                !whole
            }
        }
    }

    /// Mouse down on an island's bar or one of its tabs, past its buttons.
    pub(super) fn grab(
        &mut self,
        what: DragSource,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match what {
            DragSource::Tab(tile, tab) => {
                // A tab on its own stands where a title would, and does what that does.
                let tiles = &self.scene.lanes;
                let alone = tiles.tile(tile).is_some_and(|tile| tile.tabs.len() == 1);
                if alone && event.click_count == 2 {
                    if !self.click_closed {
                        self.act(Action::ToggleFill, cx);
                    }
                    return;
                }
                self.act(Action::SelectTab(tile, tab), cx);
            }
            DragSource::Tile(_) if event.click_count == 2 => {
                if !self.click_closed {
                    self.act(Action::ToggleFill, cx);
                }
                return;
            }
            DragSource::Tile(_) => {}
        }
        self.scene
            .drag_begin(what, on_stage(event.position, self.origin));
        self.hold(Held::Island, window, cx);
        self.wake(window, cx);
    }

    /// Escape is the strip's for as long as something is held: a message box has a key binding for
    /// it, which runs before any key listener of the window.
    fn hold(&mut self, what: Held, window: &Window, cx: &mut Context<Self>) {
        let here = window.window_handle().window_id();
        let stage = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() == here
                && event.keystroke.key == "escape"
                && stage
                    .update(cx, |stage, cx| stage.put_back(cx) && stage.use_escape(cx))
                    .unwrap_or(false)
            {
                cx.stop_propagation();
            }
        });
        self.held = Some(Hold {
            what,
            _escape: escape,
        });
    }

    /// A key that was stopped on its way in still reaches the window's first key listener, which is
    /// `islands_key_down`, and there Escape also leaves the overview.
    pub(super) fn use_escape(&mut self, cx: &mut Context<Self>) -> bool {
        self.escape_used = true;
        let stage = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = stage.update(cx, |stage, _| stage.escape_used = false);
        });
        true
    }

    fn drag(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let lost = |at: Instant| at.elapsed() > PINCH_LOST;
        if self.pinched.is_some_and(lost) {
            self.pinched = None;
            self.scene.finish_pinch();
            self.wake(window, cx);
        }
        self.middle_moved(event.position);
        if self.held.is_none() {
            return false;
        }
        // The release went somewhere else (the window lost the pointer).
        if event.pressed_button != Some(MouseButton::Left) {
            self.let_go(None, window, cx);
            return false;
        }
        self.drag_to(on_stage(event.position, self.origin), window, cx);
        true
    }

    fn drag_to(&mut self, at: Point, window: &mut Window, cx: &mut Context<Self>) {
        match self.held.as_ref().map(|hold| hold.what) {
            Some(Held::Island | Held::Zoomed(_)) => {
                self.note_tab_spots();
                self.scene.drag_move(at);
            }
            Some(Held::Gap(_)) => self.scene.resize_move(at),
            None => return,
        }
        self.wake(window, cx);
    }

    /// Returns whether something was being dragged, so the release is no click.
    fn release(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.held.is_some() && self.let_go(Some(on_stage(position, self.origin)), window, cx)
    }

    /// Ends what is held, at a place or where it came from.
    pub(super) fn let_go(
        &mut self,
        at: Option<Point>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let moved = match (self.held.take().map(|hold| hold.what), at) {
            (None, _) => return false,
            (Some(Held::Gap(_)), _) => {
                self.scene.resize_end();
                true
            }
            (Some(Held::Island), Some(at)) => {
                self.note_tab_spots();
                self.scene.drag_end(at)
            }
            (Some(Held::Zoomed(island)), Some(at)) => {
                if !self.scene.drag_end(at) {
                    self.scene.press_island(island);
                }
                true
            }
            (Some(Held::Island | Held::Zoomed(_)), None) => {
                self.scene.drag_cancel();
                false
            }
        };
        if moved {
            self.note_change();
        }
        self.taken_away(cx);
        self.wake(window, cx);
        moved
    }
}

/// Where a scroll event is in its gesture. GPUI does not tell the system's coasting from fingers, so
/// on macOS the event itself is asked.
fn gesture_phase(touch: TouchPhase) -> Phase {
    const BEGAN: u32 = 1;
    const ENDED: u32 = 8;
    const CANCELLED: u32 = 16;
    const MAY_BEGIN: u32 = 32;
    match crate::cef::current_scroll_wheel_phases() {
        Some((0, 0)) => Phase::Wheel,
        Some((0, _)) => Phase::Momentum,
        Some((phase, _)) if phase & (BEGAN | MAY_BEGIN) != 0 => Phase::Began,
        Some((phase, _)) if phase & (ENDED | CANCELLED) != 0 => Phase::Ended,
        Some(_) => Phase::Changed,
        None => match touch {
            TouchPhase::Started => Phase::Began,
            TouchPhase::Ended => Phase::Ended,
            _ => Phase::Changed,
        },
    }
}
