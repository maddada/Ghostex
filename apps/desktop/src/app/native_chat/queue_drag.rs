//! Dragging a queued message to another place in the queue's list (queue.rs `queue_menu_body`).
//!
//! CDXC:SessionChat 2026-12-30 DECISION:
//! User, of the drag label that followed the pointer in larger text: "it's too large text now and doesn't look like original. also i wish if we can do nice dragging flow for this just vertically not free fragging around like now so there's no need for drag ghost, i actually just drag the actual queued message basically". So GPUI's own drag, which always draws a label at the pointer, is not used here: the row itself follows the pointer up and down inside the list, the others make room, and on release every row glides to its place. A press anywhere on the row but its buttons can become a drag; without one it stays the click that opens the message.
//!
//! The list keeps its layout while a row is held. Each row only has the place it is drawn at
//! ([`Glide`]), and a row that must be somewhere else goes there from where it is on screen, so a
//! message that leaves the queue under a drag, or gxserver's answer to the drop, moves nothing at once.

use super::{appearance::ChatAppearance, state::NativeChatView, transcript::text};
use ghostex_gx_chat_core::composer::queue::{
    QueueRowKind, move_queue_row, queue_drop_place, queue_row_kind,
};
use gpui::{
    AnyElement, Context, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, Styled as _, Subscription, Window, canvas, point,
    px,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use web_time::Instant;

/// How far up or down the pointer travels before a press on a row is a drag rather than a click.
const DRAG_THRESHOLD_PX: f32 = 4.0;
const GLIDE_MS: f32 = 160.0;
/// How long a dropped row keeps its place while the queue has not taken the new order.
const LANDING_MS: u128 = 1500;
/// This near the end of a list with more rows, a held row scrolls it, at most this fast.
const SCROLL_EDGE: f32 = 14.0;
const SCROLL_PX_PER_SECOND: f32 = 420.0;

/// A number on its way to another one.
#[derive(Clone, Copy)]
struct Glide {
    from: f32,
    to: f32,
    since: Option<Instant>,
}

impl Glide {
    fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            since: None,
        }
    }

    fn now(&self) -> f32 {
        let Some(since) = self.since else {
            return self.to;
        };
        let done = (since.elapsed().as_secs_f32() * 1000.0 / GLIDE_MS).min(1.0);
        self.from + (self.to - self.from) * (1.0 - (1.0 - done).powi(3))
    }

    fn moving(&self) -> bool {
        self.since
            .is_some_and(|since| since.elapsed().as_secs_f32() * 1000.0 < GLIDE_MS)
    }

    fn go_to(&mut self, to: f32, still: bool) {
        if still {
            *self = Self::at(to);
        } else if (self.to - to).abs() > 0.01 {
            *self = Self {
                from: self.now(),
                to,
                since: Some(Instant::now()),
            };
        }
    }
}

/// A row pressed and maybe being dragged.
struct Hold {
    id: String,
    from: Point<Pixels>,
    /// Where the pointer is, and how far under the row's top it took hold.
    pointer: f32,
    grab: f32,
    moved: bool,
    /// Escape put it back; the button is still down.
    cancelled: bool,
    /// The place it would drop into.
    place: usize,
    scrolled: Instant,
    _escape: Option<Subscription>,
}

/// The queue's drag, and the rows still gliding after it.
#[derive(Default)]
pub(crate) struct QueueDrag {
    hold: Option<Hold>,
    /// The order a row was dropped into, until the queue has it.
    landing: Option<(Vec<String>, Instant)>,
    /// Where each row is drawn, from the list's top; empty while nothing moves.
    places: HashMap<String, Glide>,
    /// The row drawn over the others, from the start of its drag until it has settled, and how far
    /// it is lifted (0 to 1).
    lifted: Option<(String, Glide)>,
    /// A drag just ended with the event that is being handled, which is no click.
    dropped: bool,
    scroll: ScrollHandle,
}

impl QueueDrag {
    pub(super) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Whether a row is dragged, or rows still glide: the list answers no hover meanwhile.
    pub(super) fn running(&self) -> bool {
        !self.places.is_empty()
    }

    /// Whether the rows need the next frame without the pointer moving.
    pub(super) fn needs_frame(&self) -> bool {
        self.landing.is_some()
            || self.places.values().any(|glide| glide.since.is_some())
            || self
                .lifted
                .as_ref()
                .is_some_and(|(_, lift)| lift.since.is_some())
    }

    pub(super) fn place(&self, id: &str) -> Option<f32> {
        self.places.get(id).map(Glide::now)
    }

    pub(super) fn lift(&self, id: &str) -> Option<f32> {
        (self.lifted.as_ref())
            .filter(|(lifted, _)| lifted == id)
            .map(|(_, lift)| lift.now())
    }

    /// Ends a press or drag without a release; a dragged row goes back.
    /// For the list's closing only: its window may become the active one with the very press that
    /// starts a drag, so the chat losing the focus must not end it.
    pub(super) fn let_go(&mut self) {
        self.hold = None;
    }

    fn dragged(&self) -> Option<&Hold> {
        self.hold
            .as_ref()
            .filter(|hold| hold.moved && !hold.cancelled)
    }

    /// The list's first row on screen, scrolled or not.
    fn list_top(&self) -> f32 {
        f32::from(self.scroll.bounds().top() + self.scroll.offset().y)
    }

    /// How far down the list the dragged row is drawn, and the place that drops it into. Past the
    /// rows it can change places with (`queue_drop_place`) it only gives a little, so it never
    /// covers one that doesn't make room for it.
    fn aim(&mut self, kinds: &[QueueRowKind], from: usize, pitch: f32, gap: f32) -> f32 {
        let list_top = self.list_top();
        let above = -f32::from(self.scroll.offset().y);
        let shown = f32::from(self.scroll.bounds().size.height);
        let last = (kinds.len() - 1) as f32 * pitch;
        let Some(hold) = self.hold.as_mut() else {
            return from as f32 * pitch;
        };
        let wanted = hold.pointer - hold.grab - list_top;
        let first_free = queue_drop_place(kinds, from, 0) as f32 * pitch;
        let last_free = queue_drop_place(kinds, from, kinds.len()) as f32 * pitch;
        let free = wanted.clamp(first_free, last_free);
        let give = pitch * 0.25;
        let past = wanted - free;
        let free = free + past.signum() * give * (1.0 - (-past.abs() / (give * 4.0)).exp());
        // Inside the list, and inside the part of it that shows.
        let top = above.clamp(0.0, last);
        let bottom = (above + shown - (pitch - gap)).clamp(top, last);
        let y = free.clamp(top, bottom);
        // A little past the middle before it changes, so a hand held there does not flicker.
        if (y / pitch - hold.place as f32).abs() > 0.55 {
            hold.place = (y / pitch).round() as usize;
        }
        hold.place = queue_drop_place(kinds, from, hold.place);
        y
    }

    /// Scrolls a list with more rows than it shows while the dragged row is held at its end.
    /// Not past the last row it can change places with.
    fn scroll_at_edge(
        &mut self,
        kinds: &[QueueRowKind],
        from: usize,
        pitch: f32,
        gap: f32,
        scale: f32,
    ) -> bool {
        let most = f32::from(self.scroll.max_offset().y).max(0.0);
        let bounds = self.scroll.bounds();
        let highest = -(queue_drop_place(kinds, from, 0) as f32 * pitch).min(most);
        let last_free = queue_drop_place(kinds, from, kinds.len());
        let lowest = if last_free + 1 == kinds.len() {
            -most
        } else {
            let end = (last_free + 1) as f32 * pitch - gap;
            (f32::from(bounds.size.height) - end).clamp(-most, 0.0)
        };
        let Some(hold) = self
            .hold
            .as_mut()
            .filter(|hold| hold.moved && !hold.cancelled)
        else {
            return false;
        };
        // The first frame after a stop counts as one frame, not as the whole stop.
        let passed = match hold.scrolled.elapsed().as_secs_f32() {
            passed if passed > 0.05 => 0.016,
            passed => passed,
        };
        hold.scrolled = Instant::now();
        let edge = SCROLL_EDGE * scale;
        let top = hold.pointer - hold.grab;
        let over = f32::from(bounds.top()) + edge - top;
        let under = top + pitch - gap - (f32::from(bounds.bottom()) - edge);
        // Only towards the end it is pulled to: a row taken at the lower end and pulled up must not
        // scroll the list down first.
        let pulled = hold.pointer - f32::from(hold.from.y);
        let speed = if over > 0.0 && pulled < 0.0 {
            (over / edge).min(1.5)
        } else if under > 0.0 && pulled > 0.0 {
            -(under / edge).min(1.5)
        } else {
            return false;
        };
        let offset = self.scroll.offset();
        let y = f32::from(offset.y);
        if (speed > 0.0 && y >= highest) || (speed < 0.0 && y <= lowest) {
            return false;
        }
        let next = y + speed * SCROLL_PX_PER_SECOND * scale * passed;
        let next = if speed > 0.0 {
            next.min(highest)
        } else {
            next.max(lowest)
        };
        self.scroll.set_offset(point(offset.x, px(next)));
        true
    }
}

impl NativeChatView {
    /// Whether the queue's rows can be dragged now.
    pub(super) fn queue_can_reorder(&self) -> bool {
        let queue = &self.snapshot["queue"];
        !self.snapshot["sendBlockedReason"].is_string()
            && queue["prompts"].as_array().is_some_and(|all| all.len() > 1)
            && queue["capabilities"]["canReorder"] == true
    }

    /// Whether this row can: one on its way to the agent, or that gxserver has not answered for
    /// yet, keeps its place.
    pub(super) fn queue_row_moves(prompt: &Value) -> bool {
        prompt["busy"] != true
            && !text(prompt, "id")
                .starts_with(ghostex_gx_chat_core::composer::document::QUEUEING_PROMPT_ID_PREFIX)
    }

    /// The rows' ids and kinds (`queue_drop_place`), as the queue has them.
    fn queue_order(&self) -> (Vec<String>, Vec<QueueRowKind>) {
        self.snapshot["queue"]["prompts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|prompt| {
                let id = text(prompt, "id");
                let kind = queue_row_kind(&id, prompt["paused"] == true);
                (id, kind)
            })
            .unzip()
    }

    /// A left press on a row, off its buttons.
    pub(super) fn press_queue_row(
        &mut self,
        id: String,
        event: &MouseDownEvent,
        window: &mut Window,
    ) {
        self.queue_drag.hold = Some(Hold {
            id,
            from: event.position,
            pointer: f32::from(event.position.y),
            grab: 0.0,
            moved: false,
            cancelled: false,
            place: 0,
            scrolled: Instant::now(),
            _escape: None,
        });
        // The list stands in a window of its own.
        window.refresh();
    }

    /// Whether the click being handled is the end of a drag.
    pub(super) fn queue_drag_dropped(&self) -> bool {
        self.queue_drag.dropped
    }

    /// The window-wide move and release listeners of a press on a row, while there is one: the
    /// pointer may leave the row and the list.
    pub(super) fn queue_drag_listeners(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.queue_drag.hold.as_ref()?;
        let dragging = self.queue_drag.dragged().is_some();
        let chat = cx.weak_entity();
        Some(
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    if dragging {
                        window.set_window_cursor_style(gpui::CursorStyle::ClosedHand);
                    }
                    let moving = chat.clone();
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase.capture() {
                            let _ = moving
                                .update(cx, |chat, cx| chat.queue_drag_move(event, window, cx));
                        }
                    });
                    let up = chat.clone();
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                        if phase.capture() && event.button == MouseButton::Left {
                            let _ = up
                                .update(cx, |chat, cx| chat.queue_drag_release(event, window, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    fn queue_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hold) = self.queue_drag.hold.as_mut() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            // The release happened somewhere that never told us (another window): the row goes back.
            self.queue_drag.hold = None;
            window.refresh();
            return;
        }
        if hold.cancelled {
            return;
        }
        hold.pointer = f32::from(event.position.y);
        if !hold.moved {
            if f32::from((event.position.y - hold.from.y).abs()) < DRAG_THRESHOLD_PX {
                return;
            }
            let id = hold.id.clone();
            self.lift_queue_row(id, window, cx);
        }
        window.refresh();
    }

    /// The press became a drag: the row is taken from where it is on screen, so it starts still.
    fn lift_queue_row(&mut self, id: String, window: &Window, cx: &mut Context<Self>) {
        let (ids, _) = self.queue_order();
        let from = (ids.iter().position(|row| *row == id)).filter(|from| {
            self.queue_can_reorder()
                && Self::queue_row_moves(&self.snapshot["queue"]["prompts"][*from])
        });
        let Some(from) = from else {
            self.queue_drag.hold = None;
            return;
        };
        let (pitch, _) = self.queue_pitch();
        let drag = &mut self.queue_drag;
        drag.landing = None;
        for (slot, row) in ids.iter().enumerate() {
            drag.places
                .entry(row.clone())
                .or_insert_with(|| Glide::at(slot as f32 * pitch));
        }
        let y = drag.places[&id].now();
        let list_top = drag.list_top();
        let mut lift = Glide::at(drag.lift(&id).unwrap_or(0.0));
        lift.go_to(1.0, cx.reduce_motion());
        drag.lifted = Some((id, lift));
        // Escape is the drag's for as long as the button is down: it would interrupt the agent.
        let here = window.window_handle().window_id();
        let chat = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle().window_id() == here
                && event.keystroke.key == "escape"
                && chat
                    .update(cx, |chat, _| chat.cancel_queue_drag(window))
                    .unwrap_or(false)
            {
                cx.stop_propagation();
            }
        });
        if let Some(hold) = drag.hold.as_mut() {
            hold.moved = true;
            hold.grab = hold.pointer - list_top - y;
            hold.place = from;
            hold.scrolled = Instant::now();
            hold._escape = Some(escape);
        }
    }

    /// Escape: the row goes back to its place. Returns whether one was dragged.
    fn cancel_queue_drag(&mut self, window: &mut Window) -> bool {
        let Some(hold) = self.queue_drag.hold.as_mut().filter(|hold| hold.moved) else {
            return false;
        };
        hold.cancelled = true;
        window.refresh();
        true
    }

    /// The release: a drag drops the row where the others made room, a click stays a click.
    fn queue_drag_release(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ids, kinds) = self.queue_order();
        let (pitch, gap) = self.queue_pitch();
        let drag = &mut self.queue_drag;
        let mut target = None;
        if let Some(hold) = drag.hold.as_mut().filter(|hold| hold.moved) {
            drag.dropped = true;
            let from = (!hold.cancelled)
                .then(|| ids.iter().position(|row| *row == hold.id))
                .flatten();
            hold.pointer = f32::from(event.position.y);
            if let Some(from) = from {
                drag.aim(&kinds, from, pitch, gap);
                target = drag.hold.as_ref().map(|hold| (from, hold.place));
            }
            // The click this release may also be comes later in the same event.
            let chat = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = chat.update(cx, |chat, _| chat.queue_drag.dropped = false);
            });
        }
        drag.hold = None;
        if let Some((from, to)) = target.filter(|(from, to)| from != to) {
            let command =
                json!({"type":"moveQueue","promptId":ids[from].clone(),"targetId":ids[to].clone()});
            let order = move_queue_row(&ids, from as _, to as _);
            drag.landing = Some((order, Instant::now()));
            self.invoke(command, cx);
        }
        window.refresh();
    }

    /// Puts every row where this frame draws it. Before the rows are drawn, which only read it.
    pub(super) fn settle_queue_rows(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.queue_drag.places.is_empty() {
            return;
        }
        let (ids, kinds) = self.queue_order();
        let (pitch, gap) = self.queue_pitch();
        let can_reorder = self.queue_can_reorder();
        let still = cx.reduce_motion();
        let held = self.queue_drag.hold.as_ref().map(|hold| hold.id.clone());
        // Sent, deleted or on its way to the agent while it was held: nothing left to drag.
        let gone = held.as_ref().is_some_and(|held| {
            !can_reorder
                || !self.snapshot["queue"]["prompts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|prompt| text(prompt, "id") == *held && Self::queue_row_moves(prompt))
        });
        let drag = &mut self.queue_drag;
        if gone {
            match drag.hold.as_mut() {
                // Held until the button is up, so that release is no click and Escape stays the drag's.
                Some(hold) if hold.moved => hold.cancelled = true,
                _ => drag.hold = None,
            }
        }
        if (drag.landing.as_ref())
            .is_some_and(|(_, since)| since.elapsed().as_millis() > LANDING_MS)
        {
            drag.landing = None;
        }
        let from = drag
            .dragged()
            .and_then(|hold| ids.iter().position(|row| *row == hold.id));
        let scrolling =
            from.is_some_and(|from| drag.scroll_at_edge(&kinds, from, pitch, gap, p.scale));
        let held_at = from.map(|from| drag.aim(&kinds, from, pitch, gap));
        // The order the rows are drawn in: with the held one where it would drop, or as it was
        // dropped until the queue has that order too.
        let order = match (from, drag.hold.as_ref(), drag.landing.as_ref()) {
            (Some(from), Some(hold), _) => move_queue_row(&ids, from as _, hold.place as _),
            (_, _, Some((landing, _))) => {
                let mut order = ids.clone();
                order.sort_by_key(|id| {
                    landing
                        .iter()
                        .position(|row| row == id)
                        .unwrap_or(usize::MAX)
                });
                order
            }
            _ => ids.clone(),
        };
        if order == ids {
            drag.landing = None;
        }
        drag.places.retain(|id, _| ids.contains(id));
        for (slot, id) in order.iter().enumerate() {
            let home = slot as f32 * pitch;
            let glide = drag
                .places
                .entry(id.clone())
                .or_insert_with(|| Glide::at(home));
            match held_at.filter(|_| from.is_some_and(|from| ids[from] == *id)) {
                Some(y) => *glide = Glide::at(y),
                None => glide.go_to(home, still),
            }
            if !glide.moving() {
                glide.since = None;
            }
        }
        if let Some((id, lift)) = drag.lifted.as_mut() {
            let up = from.is_some_and(|from| ids[from] == *id);
            lift.go_to(if up { 1.0 } else { 0.0 }, still);
            if !lift.moving() {
                lift.since = None;
            }
            let settled = !up && lift.since.is_none();
            if settled
                && drag
                    .places
                    .get(&*id)
                    .is_none_or(|glide| glide.since.is_none())
            {
                drag.lifted = None;
            }
        }
        if from.is_none() && !drag.needs_frame() {
            drag.places.clear();
            drag.lifted = None;
            // The row may have left the pointer, which only a move tells GPUI: its buttons would
            // keep their room, unseen.
            let chat = cx.weak_entity();
            window.on_next_frame(move |window, cx| {
                // Whether a row is held now: the next press may already have come.
                let held = chat.read_with(cx, |chat, _| chat.queue_drag.hold.is_some());
                let Ok(held) = held else {
                    return;
                };
                if cx.has_active_drag() {
                    return;
                }
                let still = MouseMoveEvent {
                    position: window.mouse_position(),
                    pressed_button: held.then_some(MouseButton::Left),
                    modifiers: window.modifiers(),
                };
                window.dispatch_event(gpui::PlatformInput::MouseMove(still), cx);
            });
        }
        if scrolling || drag.needs_frame() {
            window.request_animation_frame();
        }
    }
}
