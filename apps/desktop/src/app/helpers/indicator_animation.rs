use gpui::{
    AnyElement, App, Bounds, Element, ElementId, EntityId, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, PathBuilder, Pixels, Window, WindowId, point, px,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::Hash,
    time::Duration,
};
use web_time::Instant;

/// CDXC:SessionChat 2026-09-25 WHY:
/// Every repeating indicator (chat working strip, spinners, machine tabs, the sidebar's empty state) advances on one shared thirty-frames-per-second timer. Supersedes the 2026-09-23 display-rate path for the chat: notifying one view still marks its ancestors dirty and the uncached window root renders on every draw, so each chat indicator frame rebuilt the whole window at 120 Hz on ProMotion displays and kept the main thread saturated for as long as an agent worked.
/// A view that registers through `render_indicator_frames_animation_only` keeps its cached content (the chat's transcript, native_chat/transcript_host.rs) on those frames; the others render whole. Seven frames per second (before 2026-09-23) made the compaction bar and spinners visibly step, so do not lower the rate below thirty.
/// SEE-ALSO: apps/desktop/src/app/native_chat/transcript_host.rs, apps/desktop/src/app/native_chat/render.rs, apps/desktop/src/app/native_sidebar/machines.rs.
/// CDXC:SessionChat 2026-10-01 WHY:
/// Each frame used to be armed 33ms after the render that asked for it, so the wait for the display's next frame and the render itself were added on top: measured in the GPUI web build, the account-switch card's bar got a new frame only every 50 to 85ms (about 17 per second) and jumped up to 29px at a time. Frames now land on a fixed grid, one interval after the previous frame was due, so the rate really is thirty. An indicator whose eye-tracked motion needs more (`ThrottledAnimation::frame_interval`) may ask for a shorter interval for itself, or for every display frame; keep that to short-lived indicators, for the whole-window cost above. A 16ms timer is not sixty frames: its wake-up usually misses the display frame it aimed at and draws on the one after, which measured about 27 frames a second.
pub(crate) const INDICATOR_FRAME_INTERVAL: Duration = Duration::from_millis(33);

/// CDXC:SessionChat 2026-11-09 WHY:
/// The rate for a repeating GPUI `with_animation` (`Animation::with_max_fps`), such as a modal's
/// loading spinner: uncapped, one asks for every display frame, 120 a second on ProMotion, and
/// redraws its window each time. Thirty matches the indicators above.
pub(crate) const INDICATOR_MAX_FPS: f32 = 30.0;

/// A clock idle this many intervals starts over instead of catching up on the frames it missed.
const FRAME_GRID_RESTART_INTERVALS: u32 = 4;

thread_local! {
    /// Views whose indicator frames leave their cached content alone.
    static ANIMATION_ONLY_VIEWS: RefCell<HashSet<EntityId>> = RefCell::new(HashSet::new());
    /// Views that already have an animation-only frame scheduled, with when it is due.
    static FRAME_TICKS_PENDING: RefCell<HashMap<EntityId, Instant>> = RefCell::new(HashMap::new());
    /// When each view's last animation-only frame was due, which the next one is measured from.
    static LAST_VIEW_FRAMES: RefCell<HashMap<EntityId, Instant>> = RefCell::new(HashMap::new());
    /// When each window's last shared-timer frame was due.
    static LAST_WINDOW_FRAMES: RefCell<HashMap<WindowId, Instant>> = RefCell::new(HashMap::new());
    /// Views whose coming render was asked for by an indicator frame and by nothing else.
    static ANIMATION_ONLY_RENDERS: RefCell<HashSet<EntityId>> = RefCell::new(HashSet::new());
    /// Windows with a shared-timer frame scheduled, when it is due, and the views it will notify.
    static TIMER_FRAMES_PENDING: RefCell<Vec<(WindowId, Instant, HashSet<EntityId>)>> = const { RefCell::new(Vec::new()) };
    /// When each phase-keeping animation started, and when it last drew, by its element id.
    static KEPT_PHASES: RefCell<HashMap<ElementId, (Instant, Instant)>> = RefCell::new(HashMap::new());
}

/// A phase-keeping animation not drawn for this long starts over when it is drawn again.
const KEPT_PHASE_IDLE: Duration = Duration::from_secs(1);

/// Lets the view being rendered keep what it draws cached on its indicator frames; call it from
/// that view's render. Only a view whose frame stays cheap when nothing but an indicator changed should.
pub(crate) fn render_indicator_frames_animation_only(view: EntityId) {
    ANIMATION_ONLY_VIEWS.with_borrow_mut(|views| {
        views.insert(view);
    });
}

/// Whether the render `view` is about to do was asked for by an indicator frame alone, so
/// everything it draws cached may stay cached. Consumed by the call.
pub(crate) fn take_animation_only_render(view: EntityId) -> bool {
    ANIMATION_ONLY_RENDERS.with_borrow_mut(|views| views.remove(&view))
}

/// Schedules the next indicator frame for the view being rendered, `interval` after its last one.
pub(crate) fn request_indicator_frame(interval: Duration, window: &mut Window, cx: &mut App) {
    request_indicator_frame_mode(FrameSchedule::Grid(interval), window, cx);
}

/// Schedules the next indicator frame for the view being rendered at `now + delay`, used when an
/// animation pauses on a still tail until the cycle wraps around.
pub(crate) fn request_indicator_frame_after(delay: Duration, window: &mut Window, cx: &mut App) {
    request_indicator_frame_mode(FrameSchedule::After(delay), window, cx);
}

#[derive(Clone, Copy)]
enum FrameSchedule {
    Grid(Duration),
    After(Duration),
}

fn request_indicator_frame_mode(schedule: FrameSchedule, window: &mut Window, cx: &mut App) {
    if !window.is_window_active() {
        return;
    }
    let view = window.current_view();
    if ANIMATION_ONLY_VIEWS.with_borrow(|views| views.contains(&view)) {
        request_animation_only_frame(view, schedule, window, cx);
    } else {
        request_timer_frame(view, schedule, window, cx);
    }
}

/// When the next frame of `key` is due: an interval after its last one, or after `now` for a clock
/// that has not drawn lately.
fn next_frame_due<K: Eq + Hash>(
    last_frames: &mut HashMap<K, Instant>,
    key: &K,
    interval: Duration,
    now: Instant,
) -> Instant {
    let idle = |interval: Duration, last: &Instant| {
        now.saturating_duration_since(*last) >= interval * FRAME_GRID_RESTART_INTERVALS
    };
    last_frames.retain(|_, last| !idle(INDICATOR_FRAME_INTERVAL.max(interval), last));
    match last_frames.get(key).filter(|last| !idle(interval, last)) {
        // A render that ran past the grid is followed at once rather than an interval later.
        Some(last) => (*last + interval).max(now),
        None => now + interval,
    }
}

fn request_animation_only_frame(
    view: EntityId,
    schedule: FrameSchedule,
    window: &mut Window,
    cx: &mut App,
) {
    let now = Instant::now();
    let (due, immediate) = match schedule {
        FrameSchedule::Grid(interval) => (
            LAST_VIEW_FRAMES.with_borrow_mut(|last| next_frame_due(last, &view, interval, now)),
            interval.is_zero(),
        ),
        FrameSchedule::After(delay) => (now + delay, delay.is_zero()),
    };
    // One frame per view: a later request only replaces a pending one that is due later.
    let replaced = FRAME_TICKS_PENDING.with_borrow_mut(|pending| {
        if pending.get(&view).is_some_and(|at| *at <= due) {
            return false;
        }
        pending.insert(view, due);
        true
    });
    if !replaced {
        return;
    }
    if immediate {
        draw_view_next_frame(view, due, window);
        return;
    }
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(due.saturating_duration_since(Instant::now()))
            .await;
        if FRAME_TICKS_PENDING.with_borrow(|pending| pending.get(&view) != Some(&due)) {
            // A sooner frame took this one's place.
            return;
        }
        let scheduled = handle.update(cx, |_, window, _| {
            if window.is_window_active() {
                draw_view_next_frame(view, due, window);
            } else {
                FRAME_TICKS_PENDING.with_borrow_mut(|pending| {
                    pending.remove(&view);
                });
            }
        });
        if scheduled.is_err() {
            FRAME_TICKS_PENDING.with_borrow_mut(|pending| {
                pending.remove(&view);
            });
        }
    })
    .detach();
}

/// Draws `view`'s animation-only frame `due` with the window's next frame.
fn draw_view_next_frame(view: EntityId, due: Instant, window: &mut Window) {
    // Runs before the next draw, in its own update, so nothing can notify `view` between the
    // check below and the render it asks for.
    window.on_next_frame(move |window, cx| {
        FRAME_TICKS_PENDING.with_borrow_mut(|pending| {
            pending.remove(&view);
        });
        if !window.is_window_active() {
            return;
        }
        LAST_VIEW_FRAMES.with_borrow_mut(|last| {
            last.insert(view, due);
        });
        // A flag the view does not consume (it left the tree before this draw) is harmless: the
        // cached transcript's element state goes with it, and the next draw renders it whole.
        if !window.view_is_pending_render(view) {
            ANIMATION_ONLY_RENDERS.with_borrow_mut(|views| {
                views.insert(view);
            });
        }
        cx.notify(view);
    });
}

fn request_timer_frame(view: EntityId, schedule: FrameSchedule, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let window_id = handle.window_id();
    let now = Instant::now();
    let due = match schedule {
        FrameSchedule::Grid(interval) => LAST_WINDOW_FRAMES
            .with_borrow_mut(|last| next_frame_due(last, &window_id, interval, now)),
        FrameSchedule::After(delay) => now + delay,
    };
    // One frame per window for all its views: a later request joins it, and moves it sooner when
    // it asks for a sooner frame.
    let replaced = TIMER_FRAMES_PENDING.with_borrow_mut(|pending| {
        if let Some((_, at, views)) = pending.iter_mut().find(|(id, _, _)| *id == window_id) {
            views.insert(view);
            if *at <= due {
                return false;
            }
            *at = due;
        } else {
            pending.push((window_id, due, HashSet::from([view])));
        }
        true
    });
    if !replaced {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(due.saturating_duration_since(Instant::now()))
            .await;
        let views = TIMER_FRAMES_PENDING.with_borrow_mut(|pending| {
            let index = pending
                .iter()
                .position(|(id, at, _)| *id == window_id && *at == due)?;
            Some(pending.swap_remove(index).2)
        });
        let Some(views) = views else {
            // A sooner frame took this one's place.
            return;
        };
        LAST_WINDOW_FRAMES.with_borrow_mut(|last| {
            last.insert(window_id, due);
        });
        let _ = handle.update(cx, |_, window, cx| {
            if !window.is_window_active() {
                return;
            }
            for view in views {
                cx.notify(view);
            }
        });
    })
    .detach();
}

/// A repeating animation element that advances at the indicator rate of the view it is in.
pub(crate) struct ThrottledAnimation<E> {
    id: ElementId,
    period: Duration,
    frame_interval: Duration,
    keep_phase: bool,
    start_override: Option<Instant>,
    max_cycles: Option<u32>,
    pause_before: Option<f32>,
    pause_after: Option<f32>,
    countdown: Option<Duration>,
    last_progress: f32,
    finished: bool,
    element: Option<E>,
    animator: Box<dyn Fn(E, f32) -> E + 'static>,
}

struct ThrottledAnimationState {
    start: Instant,
}

pub(crate) trait ThrottledAnimationExt: Sized {
    /// `animator` receives the progress 0..1 through `period`; the animation repeats.
    fn with_throttled_animation(
        self,
        id: impl Into<ElementId>,
        period: Duration,
        animator: impl Fn(Self, f32) -> Self + 'static,
    ) -> ThrottledAnimation<Self> {
        ThrottledAnimation {
            id: id.into(),
            period,
            frame_interval: INDICATOR_FRAME_INTERVAL,
            keep_phase: false,
            start_override: None,
            max_cycles: None,
            pause_before: None,
            pause_after: None,
            countdown: None,
            last_progress: 0.0,
            finished: false,
            element: Some(self),
            animator: Box::new(animator),
        }
    }
}

impl<E: IntoElement + 'static> ThrottledAnimationExt for E {}

impl<E> ThrottledAnimation<E> {
    /// Advances this animation every `interval` instead of at the shared indicator rate, and on
    /// every display frame for `Duration::ZERO`. Only for short-lived motion the eye follows, such
    /// as a bar sweeping across a track (see `INDICATOR_FRAME_INTERVAL` for what each frame costs).
    pub(crate) fn frame_interval(mut self, interval: Duration) -> Self {
        self.frame_interval = interval;
        self
    }

    /// Carries on from where the animation with the same id was when it is drawn somewhere else in
    /// the tree, rather than starting over: an indicator the pane draws over the chat moves into
    /// the chat and back (native_chat/indicator_overlay.rs), and each move is a new element.
    pub(crate) fn keep_phase(mut self) -> Self {
        self.keep_phase = true;
        self
    }

    /// Anchors this animation's start time to `start` instead of mounting time, so finite
    /// animations keep their elapsed progress across unmounts or overlay lifts.
    pub(crate) fn start_at(mut self, start: Instant) -> Self {
        self.start_override = Some(start);
        self
    }

    /// Caps this animation to `cycles` repetitions, after which it renders at progress `1.0` and
    /// stops scheduling frames.
    pub(crate) fn max_cycles(mut self, cycles: u32) -> Self {
        self.max_cycles = Some(cycles);
        self
    }

    /// Progress threshold in `0.0..1.0` before which the animation holds a still frame, so
    /// `prepaint` schedules the next frame at `threshold` instead of ticking through identical
    /// frames.
    pub(crate) fn pause_before(mut self, threshold: f32) -> Self {
        self.pause_before = Some(threshold);
        self
    }

    /// Progress threshold in `0.0..1.0` after which the animation holds a still frame until the
    /// cycle wraps back to `0.0`, so `prepaint` schedules the next frame at wrap-around instead of
    /// ticking through identical frames.
    pub(crate) fn pause_after(mut self, threshold: f32) -> Self {
        self.pause_after = Some(threshold);
        self
    }

    /// For what shows the time that is left rather than the phase. With Reduce Motion it is
    /// still drawn again at every whole second, or its number would stand still; once no time is
    /// left it asks for no more frames.
    pub(crate) fn counting_down(mut self, left: Duration) -> Self {
        self.countdown = Some(left);
        self
    }
}

/// When the phase-keeping animation `id` started: its earlier start while it drew within the last
/// second, else now.
fn kept_phase_start(id: &ElementId) -> Instant {
    let now = Instant::now();
    KEPT_PHASES.with_borrow_mut(|phases| {
        phases.retain(|_, (_, seen)| now.saturating_duration_since(*seen) < KEPT_PHASE_IDLE);
        phases.get(id).map_or(now, |(start, _)| *start)
    })
}

/// The phase-keeping animation `id`, started at `start`, drew now.
fn note_kept_phase(id: &ElementId, start: Instant) {
    KEPT_PHASES.with_borrow_mut(|phases| {
        phases.insert(id.clone(), (start, Instant::now()));
    });
}

impl<E: IntoElement + 'static> IntoElement for ThrottledAnimation<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: IntoElement + 'static> Element for ThrottledAnimation<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        window.with_element_state(
            id.expect("a throttled animation carries an element id"),
            |state: Option<ThrottledAnimationState>, window| {
                let state = match state {
                    Some(state) => state,
                    None => ThrottledAnimationState {
                        start: self.start_override.unwrap_or_else(|| {
                            if self.keep_phase {
                                kept_phase_start(&self.id)
                            } else {
                                Instant::now()
                            }
                        }),
                    },
                };
                if self.keep_phase {
                    // For the element that takes this one's place.
                    note_kept_phase(&self.id, state.start);
                }
                let paused = cx.reduce_motion() || !window.is_window_active();
                let period_secs = self.period.as_secs_f32();
                let (progress, finished) = if let Some(max_cycles) = self.max_cycles {
                    let elapsed_cycles = if period_secs > 0.0 {
                        state.start.elapsed().as_secs_f32() / period_secs
                    } else {
                        max_cycles as f32
                    };
                    if elapsed_cycles >= max_cycles as f32 {
                        (1.0, true)
                    } else if paused {
                        (0.0, false)
                    } else {
                        let cycle_ix = elapsed_cycles.floor() as u32;
                        let progress = elapsed_cycles.fract();
                        let done_in_tail = cycle_ix + 1 >= max_cycles
                            && self
                                .pause_after
                                .is_some_and(|threshold| progress >= threshold);
                        (progress, done_in_tail)
                    }
                } else if paused {
                    (0.0, false)
                } else if period_secs > 0.0 {
                    (
                        (state.start.elapsed().as_secs_f32() / period_secs).fract(),
                        false,
                    )
                } else {
                    (0.0, false)
                };
                self.last_progress = progress;
                self.finished = finished;
                let element = self
                    .element
                    .take()
                    .expect("a throttled animation lays out once per frame");
                let mut element = (self.animator)(element, progress).into_any_element();
                let layout_id = element.request_layout(window, cx);
                ((layout_id, element), state)
            },
        )
    }

    /// CDXC:SessionChat 2026-10-23 WHY:
    /// The next frame is asked for here rather than at layout, and only while the indicator is
    /// inside the clip it is painted in. One scrolled out of a list (a busy machine's spinner in a
    /// long sidebar, a loading row overdrawn past the transcript's edge) used to keep its window
    /// drawing thirty times a second for nothing anyone could see. Scrolling it back in redraws
    /// the view, whose prepaint asks again. A window that is minimized or covered draws no frames,
    /// so its indicators stop after the frame already asked for.
    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
        if let Some(left) = self.countdown {
            if left.is_zero() || !bounds.intersects(&window.content_mask().bounds) {
                return;
            }
            if cx.reduce_motion() {
                // Past the whole second, where the number changes.
                let wait = Duration::from_nanos(left.subsec_nanos().into());
                request_indicator_frame_after(wait + Duration::from_millis(2), window, cx);
                return;
            }
        }
        if !self.finished
            && !cx.reduce_motion()
            && window.is_window_active()
            && bounds.intersects(&window.content_mask().bounds)
        {
            if let Some(threshold) = self.pause_before
                && self.last_progress < threshold
            {
                let remaining =
                    (threshold - self.last_progress).max(0.0) * self.period.as_secs_f32();
                // Add 2ms so timer jitter lands cleanly past the pause instead of re-entering it
                // for one extra frame.
                let wait = Duration::from_secs_f32(remaining) + Duration::from_millis(2);
                if wait > self.frame_interval {
                    request_indicator_frame_after(wait, window, cx);
                    return;
                }
            }
            if let Some(threshold) = self.pause_after
                && self.last_progress >= threshold
            {
                let remaining = (1.0 - self.last_progress).max(0.0) * self.period.as_secs_f32();
                // Add 2ms so timer jitter lands cleanly after wrap-around instead of re-entering
                // the paused tail for one extra frame.
                let wait = Duration::from_secs_f32(remaining) + Duration::from_millis(2);
                if wait > self.frame_interval {
                    request_indicator_frame_after(wait, window, cx);
                    return;
                }
            }
            request_indicator_frame(self.frame_interval, window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// Paints a progress ring in the middle of `bounds`: a full circle in `track`, and over it an arc
/// from noon, clockwise, for `share` (0 to 1) in `fill`.
pub(crate) fn paint_progress_ring(
    bounds: Bounds<Pixels>,
    radius: f32,
    stroke: f32,
    share: f32,
    track: Hsla,
    fill: Hsla,
    window: &mut Window,
) {
    let center = bounds.center();
    let (center_x, center_y) = (f32::from(center.x), f32::from(center.y));
    let radii = point(px(radius), px(radius));
    let mut circle = PathBuilder::stroke(px(stroke));
    circle.move_to(point(px(center_x + radius), px(center_y)));
    for x in [center_x - radius, center_x + radius] {
        circle.arc_to(radii, px(0.0), false, true, point(px(x), px(center_y)));
    }
    if let Ok(path) = circle.build() {
        window.paint_path(path, track);
    }
    if share <= 0.0 {
        return;
    }
    // Cap just under a full turn so the arc endpoint never coincides with its
    // start point (a zero-length lyon arc would drop the full-progress ring).
    let sweep = share.min(0.999) * std::f32::consts::TAU;
    let end_angle = -std::f32::consts::FRAC_PI_2 + sweep;
    let mut arc = PathBuilder::stroke(px(stroke));
    arc.move_to(point(px(center_x), px(center_y - radius)));
    arc.arc_to(
        radii,
        px(0.0),
        sweep > std::f32::consts::PI,
        true,
        point(
            px(center_x + radius * end_angle.cos()),
            px(center_y + radius * end_angle.sin()),
        ),
    );
    if let Ok(path) = arc.build() {
        window.paint_path(path, fill);
    }
}
