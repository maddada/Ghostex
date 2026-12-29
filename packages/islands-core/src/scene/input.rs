//! Fingers on the trackpad, the wheel, pinches and the pointer.
//!
//! Two fingers sideways slide the strip, which always comes to rest on a stop (`coast`). While a
//! chat has the focus, up and down belongs to the island under the pointer (its chat scrolls), except over the
//! ground, an island's bar, a gap or a slice at the edge, where it changes lanes. With nothing
//! focused, or with the keys for it held, it changes lanes from anywhere. A web page or a view that
//! can scroll sideways under the pointer gets a swipe before the strip does, which has it from the
//! edge. A gesture keeps the direction it started with, and whoever it began with. So do the
//! notches of a mouse wheel turned sideways, until it rests.
//!
//! CDXC:Islands 2026-12-23 DECISION:
//! The user: "if no chat or browser tab is focused then i want 2 finger swipe up/down inside the app to go between the different lanes" and "pinching to zoom out gesture should take us to the overview look".

use super::coast::Base;
use super::*;
use crate::action::Action;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Two fingers touched the trackpad (`NSEventPhaseMayBegin` or `Began`).
    Began,
    Changed,
    Ended,
    /// The system's coasting after the fingers left.
    Momentum,
    /// A mouse wheel: no phases.
    Wheel,
}

#[derive(Clone, Copy, Debug)]
pub struct Scroll {
    pub pos: Point,
    pub dx: f32,
    pub dy: f32,
    pub phase: Phase,
    pub shift: bool,
    /// How far a wheel turns in one notch, which a wheel with finer steps sends in parts; 0 when
    /// each of its events is one.
    pub notch: f32,
    /// The keys for it are held, so it is the lanes' wherever the pointer is.
    pub always: bool,
    pub sideways: Sideways,
    /// When the fingers did it, on the clock of `Scene::tick`. A frame that takes long draws a whole
    /// flick at once, and by the time of the frame it would have had no speed at all.
    pub at: f64,
}

/// Who a swipe to the side over an island's content is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sideways {
    #[default]
    Strip,
    Content,
    /// The content has not said yet. The strip stands still, and catches up when it gets the swipe.
    Asked,
    /// The content's as far as it has room towards its start and its end.
    Scrolls {
        to_start: bool,
        to_end: bool,
    },
}

impl Sideways {
    /// The same for fingers or a wheel going by `dx`: more than 0 shows what is towards the start.
    fn going(self, dx: f32) -> Self {
        match self {
            Self::Scrolls { to_start, .. } if dx > 0.0 && to_start => Self::Content,
            Self::Scrolls { to_end, .. } if dx < 0.0 && to_end => Self::Content,
            Self::Scrolls { .. } => Self::Strip,
            whose => whose,
        }
    }
}

/// Who gets a scroll event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The strip used it: do not let content see it.
    Taken,
    Content,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// Between two columns, by their index in the lane.
    Columns { left: usize, right: usize },
    /// Between two islands of a stack.
    Stack { col: usize, above: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Island {
        tile: TileId,
        /// In its bar.
        bar: bool,
        whole: bool,
    },
    Gap(Edge),
    /// The overview's empty space beside a lane's islands.
    Row(LaneId),
    /// A lane's name band in the overview.
    Label(LaneId),
    /// The ground.
    Nothing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Track {
    #[default]
    None,
    /// Which way is not clear yet.
    Deciding,
    Strip {
        lane: LaneId,
        from: f32,
        raw: f32,
    },
    Lanes {
        from: f32,
        raw: f32,
    },
    /// Steps in the overview.
    Steps {
        x: f32,
        y: f32,
    },
    Content,
}

#[derive(Debug, Default)]
pub(crate) struct Swipe {
    pub(crate) track: Track,
    sum: Point,
    /// How far the fingers were when it was clear that they go to the side, while the content has
    /// not said whose that is.
    asked_at: Option<f32>,
    /// Recent (time, position) of what the fingers move, for the speed at release.
    trail: Vec<(f64, f32)>,
    /// The same of the fingers alone, while nobody has the swipe yet.
    undecided: Vec<(f64, Point)>,
    /// The fingers left before the page said whose the swipe is.
    lifted: Option<Scroll>,
    /// How far the strip still is from the fingers that got it late.
    behind: Option<Spring>,
    /// The strip stands still under fingers that caught it coasting and have not said yet what they
    /// are up to.
    pub(crate) caught: Option<LaneId>,
    /// Where it counts from, when not from where the strip rests.
    pub(crate) base: Option<Base>,
    /// Coasting after a gesture the lanes used is ignored.
    eat_momentum: bool,
    wheel_at: f64,
    /// The part of a notch a wheel has turned, and when it last did.
    turned: f32,
    turned_at: f64,
    /// When the content last had a notch to the side.
    content_at: f64,
}

impl Swipe {
    pub(crate) fn on_strip(&self) -> bool {
        matches!(self.track, Track::Strip { .. }) || self.caught.is_some()
    }

    pub(crate) fn strip_of(&self, id: LaneId) -> bool {
        matches!(self.track, Track::Strip { lane, .. } if lane == id) || self.caught == Some(id)
    }

    pub(crate) fn on_lanes(&self) -> bool {
        matches!(self.track, Track::Lanes { .. })
    }

    fn sample(&mut self, now: f64, v: f32) {
        self.trail.push((now, v));
        self.trail.retain(|t| now - t.0 < TRAIL);
    }

    /// Nobody has the swipe yet. Fingers that only lie there are not slow ones.
    fn note_undecided(&mut self, s: Scroll) {
        if s.dx != 0.0 || s.dy != 0.0 {
            self.undecided.push((s.at, self.sum));
            self.undecided.retain(|t| s.at - t.0 < TRAIL);
        }
    }

    /// The fingers were on their way before it was clear whose swipe it is, and their speed counts from
    /// then on: a flick can be over by the time a page has answered. What they do `now` is `follow`'s.
    fn trail_so_far(&mut self, now: f64, place: impl Fn(Point) -> f32) {
        let before = self.undecided.drain(..).filter(|(t, _)| *t < now);
        self.trail = before.map(|(t, p)| (t, place(p))).collect();
    }

    pub(crate) fn speed(&self, now: f64) -> f32 {
        let (Some(a), Some(b)) = (self.trail.first(), self.trail.last()) else {
            return 0.0;
        };
        // Fingers that rested before lifting throw nothing.
        if now - b.0 > 0.06 || b.0 - a.0 < 0.004 {
            return 0.0;
        }
        (b.1 - a.1) / (b.0 - a.0) as f32
    }
}

/// Past an end the strip follows less and less.
fn rubber(over: f32, size: f32) -> f32 {
    let c = 0.5;
    over.signum() * (1.0 - 1.0 / (over.abs() * c / size + 1.0)) * size
}

fn rubber_in(v: f32, min: f32, max: f32, size: f32) -> f32 {
    if v < min {
        min + rubber(v - min, size)
    } else if v > max {
        max + rubber(v - max, size)
    } else {
        v
    }
}

/// How far a gap can be taken over the edge of the islands beside it: their border and the point
/// next to it, so that what looks like the gap's edge is the gap's.
const GAP_REACH: f32 = 2.0;
/// The speed at release is that of this many seconds.
const TRAIL: f64 = 0.09;
/// How soon a strip that got its swipe late is with the fingers.
const CATCH_UP: Params = Params {
    response: 0.14,
    damping: 1.0,
};
/// How far a throw of this speed carries, in seconds of travel.
const COAST: f32 = 0.16;
/// Fingers move this far before their direction counts.
const DECIDED: f32 = 3.0;
/// A mouse wheel's notches move one island or lane each, this many seconds apart at least.
const NOTCH: f64 = 0.16;
/// A wheel that rested this long, in seconds, begins its next notch anew.
const TURN_REST: f64 = 0.5;
/// Fingers travel less than a whole view to change the lane.
const LANE_GAIN: f32 = 2.2;
/// Fingers travel this far for one island or one lane in the overview.
const STEP: f32 = 70.0;

impl Scene {
    pub fn hit(&self, p: Point) -> Hit {
        let frame = self.frame();
        // Before the islands: it reaches a little over their edges.
        if !self.in_overview()
            && let Some((edge, _)) = self.gap_rects().into_iter().find(|(_, r)| r.contains(p))
        {
            return Hit::Gap(edge);
        }
        for i in frame.islands.iter().rev().filter(|i| !i.closing) {
            if i.visible.contains(p) {
                return Hit::Island {
                    tile: i.tile,
                    bar: p.y - i.rect.y < self.header * i.scale,
                    whole: i.whole,
                };
            }
        }
        if !self.in_overview() {
            return Hit::Nothing;
        }
        let Some(lane) = self.lane_at(p) else {
            return Hit::Nothing;
        };
        let label = |r: &RowFrame| r.lane == lane && r.label.is_some_and(|l| l.contains(p));
        if frame.rows.iter().any(label) {
            Hit::Label(lane)
        } else {
            Hit::Row(lane)
        }
    }

    /// The lane of the user's whose row of the overview this is in, with its name's band.
    pub(crate) fn lane_at(&self, p: Point) -> Option<LaneId> {
        let rows = self.frame().rows;
        let made = |r: &&RowFrame| !r.ungrouped;
        let row = rows.iter().filter(made).find(|r| {
            let top = r.label.map_or(r.rect.y, |l| l.y);
            p.y >= top && p.y < r.rect.bottom() + OVERVIEW_ROW * 0.5
        })?;
        Some(row.lane)
    }

    /// The gaps that can be dragged, where they are on the stage now and as far as `hit` takes a
    /// press for theirs. None can be while zoomed out.
    pub fn gaps(&self) -> Vec<(Edge, Rect)> {
        if self.overview.value != 0.0 || self.in_overview() {
            return Vec::new();
        }
        self.gap_rects()
    }

    fn gap_rects(&self) -> Vec<(Edge, Rect)> {
        let mut out = Vec::new();
        let Some(lane) = self.lanes.current() else {
            return out;
        };
        let Some(layout) = self.layout_of(lane.id) else {
            return out;
        };
        let map = self.lane_map(lane.id);
        for pair in layout.columns.windows(2) {
            let ((left, x, w), (right, to, _)) = (pair[0], pair[1]);
            let from = x + w - GAP_REACH;
            let gap = Rect::new(from, 0.0, to + GAP_REACH - from, self.view.h);
            out.push((Edge::Columns { left, right }, map.rect(gap)));
        }
        for &(col, x, w) in &layout.columns {
            let tiles = &lane.columns[col].tiles;
            for (above, tile) in tiles.iter().enumerate().take(tiles.len().saturating_sub(1)) {
                if let Some(r) = layout.rect(tile.id) {
                    let gap = Rect::new(x, r.bottom() - GAP_REACH, w, GAP + 2.0 * GAP_REACH);
                    out.push((Edge::Stack { col, above }, map.rect(gap)));
                }
            }
        }
        out
    }

    /// Mouse down on an island. Returns whether the content may have the click too: a slice of an
    /// off screen island only slides into view, and one in the overview only zooms in.
    pub fn press_island(&mut self, tile: TileId) -> bool {
        let Some(whole) = self
            .frame()
            .islands
            .iter()
            .find(|i| i.tile == tile)
            .map(|i| i.whole)
        else {
            return false;
        };
        let over = self.in_overview();
        if self.focused().map(|t| t.id) != Some(tile) {
            self.act(Action::FocusTile(tile));
        } else if !whole {
            self.relayout(true);
        }
        whole && !over
    }

    /// Mouse down on a lane beside its islands in the overview: back into it.
    pub fn press_row(&mut self, lane: LaneId) {
        self.act(Action::LaneById(lane));
        self.leave_overview();
        self.relayout(true);
    }

    /// Whether fingers are on the lanes or have not said yet which way they go.
    pub fn swiping(&self) -> bool {
        !matches!(self.swipe.track, Track::None | Track::Content)
    }

    /// Whether scrolling up and down here belongs to the content.
    fn scrolls_vertically(&self, p: Point) -> bool {
        // With one lane there is no other to go to, so the chat under the pointer always scrolls.
        if self.focused().is_none() && self.lanes.list().len() > 1 {
            return false;
        }
        self.on_content(p)
    }

    /// Over what an island shows, past its bar.
    fn on_content(&self, p: Point) -> bool {
        matches!(
            self.hit(p),
            Hit::Island {
                bar: false,
                whole: true,
                ..
            }
        )
    }

    pub fn scroll(&mut self, s: Scroll) -> Route {
        match s.phase {
            Phase::Wheel => return self.wheel(s),
            Phase::Momentum => {
                return if self.swipe.eat_momentum {
                    Route::Taken
                } else {
                    Route::Content
                };
            }
            Phase::Began => {
                self.finish_pinch();
                // The system says twice that fingers came down: as they touch and as they move.
                let caught = match self.swipe.caught.take().zip(self.swipe.base) {
                    Some(caught) => Some(caught),
                    None => {
                        self.finish_swipe();
                        self.catch_strip()
                    }
                };
                let (caught, base) = caught.unzip();
                self.swipe = Swipe {
                    track: Track::Deciding,
                    caught,
                    base,
                    wheel_at: self.swipe.wheel_at,
                    ..Default::default()
                };
            }
            Phase::Changed | Phase::Ended => {}
        }
        if self.swipe.track == Track::None {
            // The fingers are gone, or came down somewhere else: this is coasting, whatever it is
            // called, and never takes hold of the strip.
            return if self.swipe.eat_momentum {
                Route::Taken
            } else {
                Route::Content
            };
        }
        let mut s = s;
        if self.swipe.track == Track::Deciding {
            self.swipe.sum.x += s.dx;
            self.swipe.sum.y += s.dy;
            let sum = self.swipe.sum;
            if sum.x.hypot(sum.y) < DECIDED && self.swipe.asked_at.is_none() {
                self.swipe.note_undecided(s);
                if s.phase == Phase::Ended {
                    self.lift(s.at);
                }
                return Route::Content;
            }
            let sideways = self.swipe.asked_at.is_some() || sum.x.abs() > sum.y.abs() * 1.1;
            let whose = match s.sideways {
                _ if !sideways || self.in_overview() || !self.on_content(s.pos) => Sideways::Strip,
                whose => whose.going(sum.x),
            };
            if whose == Sideways::Asked {
                self.swipe.asked_at.get_or_insert(sum.x - s.dx);
                self.swipe.note_undecided(s);
                if s.phase == Phase::Ended {
                    self.swipe.lifted = Some(s);
                }
                return Route::Content;
            }
            let late = self.swipe.asked_at.take().map(|from| sum.x - from);
            if let Some(late) = late {
                s.dx = late;
            }
            self.swipe.track = if whose == Sideways::Content {
                Track::Content
            } else {
                self.track_for(s, sideways)
            };
            self.swipe.eat_momentum = self.swipe.track != Track::Content;
            let view = self.view.h;
            match self.swipe.track {
                Track::Strip { from, .. } => {
                    let start = sum.x - s.dx;
                    self.swipe.trail_so_far(s.at, |p| from - (p.x - start));
                    self.swipe.behind = late.map(|late| {
                        let mut behind = Spring::new(late, CATCH_UP);
                        behind.to(0.0);
                        behind
                    });
                }
                Track::Lanes { from, .. } => {
                    let start = sum.y - s.dy;
                    let place = |p: Point| from - (p.y - start) * LANE_GAIN / view;
                    self.swipe.trail_so_far(s.at, place);
                }
                _ => {}
            }
            // From here on the strip follows the fingers, or they are not for it.
            if let Some(caught) = self.swipe.caught.take()
                && !self.swipe.on_strip()
            {
                self.let_strip_go(caught);
            }
        }
        let route = if self.swipe.track == Track::Content {
            Route::Content
        } else {
            self.follow(s);
            Route::Taken
        };
        if s.phase == Phase::Ended {
            self.lift(s.at);
        }
        route
    }

    fn track_for(&self, s: Scroll, sideways: bool) -> Track {
        if self.in_overview() {
            return Track::Steps { x: 0.0, y: 0.0 };
        }
        let Some(lane) = self.lanes.current().map(|l| l.id) else {
            return Track::Content;
        };
        if sideways {
            let from = self.strips.get(&lane).map_or(0.0, |s| s.cam.value);
            return Track::Strip {
                lane,
                from,
                raw: from,
            };
        }
        if s.always || !self.scrolls_vertically(s.pos) {
            let from = self.lane_pos.value;
            return Track::Lanes { from, raw: from };
        }
        Track::Content
    }

    fn follow(&mut self, s: Scroll) {
        match &mut self.swipe.track {
            Track::Strip { raw, .. } => {
                *raw -= s.dx;
                let raw = *raw;
                self.swipe.sample(s.at, raw);
                self.hold_strip();
            }
            Track::Lanes { from, raw } => {
                *raw -= s.dy * LANE_GAIN / self.view.h;
                *raw = raw.clamp(*from - 1.2, *from + 1.2);
                let raw = *raw;
                let last = self.lanes.list().len() as f32 - 1.0;
                self.lane_pos.value = rubber_in(raw, 0.0, last, 0.35);
                self.lane_pos.velocity = 0.0;
                self.swipe.sample(s.at, raw);
            }
            Track::Steps { x, y } => {
                *x -= s.dx;
                *y -= s.dy;
                let (sx, sy) = (*x, *y);
                if sx.abs() > STEP {
                    *x = 0.0;
                    self.act(if sx > 0.0 {
                        Action::FocusRight
                    } else {
                        Action::FocusLeft
                    });
                } else if sy.abs() > STEP {
                    *y = 0.0;
                    self.step_row(if sy > 0.0 { 1 } else { -1 });
                }
            }
            Track::None | Track::Deciding | Track::Content => {}
        }
    }

    /// The fingers left before the page said whose the swipe is, so the app asks again every frame.
    pub fn waits_for_page(&self) -> bool {
        self.swipe.lifted.is_some()
    }

    /// Now it is `whose`: the swipe ends as it would have then, with the speed it had then.
    pub fn page_said(&mut self, whose: Sideways) -> Route {
        let end = self.swipe.lifted.take();
        end.map_or(Route::Content, |end| {
            self.scroll(Scroll {
                dx: 0.0,
                dy: 0.0,
                sideways: whose,
                ..end
            })
        })
    }

    /// Puts the strip where the fingers have it, or as near as it got when it had to wait for them.
    fn hold_strip(&mut self) {
        let Track::Strip { lane, raw, .. } = self.swipe.track else {
            return;
        };
        let behind = self.swipe.behind.map_or(0.0, |behind| behind.value);
        if let Some(strip) = self.strips.get_mut(&lane) {
            let max = strip.layout.max_cam;
            strip.cam.value = rubber_in(raw + behind, 0.0, max, self.view.w * 0.55);
            strip.cam.velocity = 0.0;
        }
    }

    /// Once per frame. Returns whether the strip is still on its way to the fingers.
    pub(crate) fn catch_up_with_fingers(&mut self, dt: f32) -> bool {
        let Some(behind) = &mut self.swipe.behind else {
            return false;
        };
        if !behind.step(dt) {
            self.swipe.behind = None;
        }
        self.hold_strip();
        self.swipe.behind.is_some()
    }

    pub(crate) fn finish_swipe(&mut self) {
        self.lift(self.now);
    }

    /// The fingers left: rest on the stop the movement was heading for.
    fn lift(&mut self, at: f64) {
        let track = std::mem::take(&mut self.swipe.track);
        let speed = self.swipe.speed(at);
        self.swipe.behind = None;
        self.swipe.lifted = None;
        if let Some(caught) = self.swipe.caught.take() {
            self.let_strip_go(caught);
        }
        match track {
            Track::Strip { lane, from, raw } => self.land_strip(lane, from, raw, speed),
            Track::Lanes { from, raw } => {
                // From where it was going: a swipe that catches the lanes on their way counts from
                // there.
                let start = from.round();
                let to = (raw + speed * COAST).clamp(start - 1.0, start + 1.0);
                let to = if (to - from).abs() > 0.28 {
                    from + (to - from).signum()
                } else {
                    from
                };
                self.lane_pos.velocity = speed.clamp(-6.0, 6.0);
                let last = self.lanes.list().len() as f32 - 1.0;
                self.swipe_to_lane(to.round().clamp(0.0, last) as i32);
            }
            Track::None | Track::Deciding | Track::Steps { .. } | Track::Content => {}
        }
        self.swipe.base = None;
    }

    /// Lanes changed with nothing focused stay that way, so the next swipe goes on to the next lane
    /// instead of scrolling the chat that happens to be under the pointer.
    fn swipe_to_lane(&mut self, to: i32) {
        // One with nothing open on the way has no focus either, and takes it from none of the others.
        let nothing = self.unfocused;
        if self.go_lane(to) && nothing {
            self.blur();
        }
    }

    /// A mouse wheel moves one island or one lane per notch.
    fn wheel(&mut self, s: Scroll) -> Route {
        let (dx, dy) = if s.shift && s.dx == 0.0 {
            (s.dy, 0.0)
        } else {
            (s.dx, s.dy)
        };
        if dx == 0.0 && dy == 0.0 {
            return Route::Content;
        }
        let sideways = dx.abs() > dy.abs();
        if !sideways && !self.in_overview() && !s.always && self.scrolls_vertically(s.pos) {
            return Route::Content;
        }
        if sideways && self.wheel_scrolls(s, dx) {
            self.swipe.content_at = self.now;
            return Route::Content;
        }
        if self.now - self.swipe.wheel_at < NOTCH {
            return Route::Taken;
        }
        let turn = if sideways { dx } else { dy };
        let swipe = &mut self.swipe;
        if swipe.turned * turn < 0.0 || self.now - swipe.turned_at > TURN_REST {
            swipe.turned = 0.0;
        }
        swipe.turned += turn;
        swipe.turned_at = self.now;
        if swipe.turned.abs() < s.notch {
            return Route::Taken;
        }
        swipe.turned = 0.0;
        self.swipe.wheel_at = self.now;
        self.step(sideways, turn < 0.0);
        Route::Taken
    }

    /// Whether a notch to the side is for what it is over. One that brings the content to its edge is
    /// followed by more of the same turn, which would take the strip away from under the pointer.
    fn wheel_scrolls(&self, s: Scroll, dx: f32) -> bool {
        let Sideways::Scrolls { .. } = s.sideways else {
            return false;
        };
        let turning = |since: f64| self.now - since < TURN_REST;
        !self.in_overview()
            && self.on_content(s.pos)
            && !turning(self.swipe.wheel_at)
            && (turning(self.swipe.content_at) || s.sideways.going(dx) == Sideways::Content)
    }

    /// One island along the lane, or one lane on: what a notch of a mouse wheel is worth.
    pub fn step(&mut self, sideways: bool, on: bool) {
        if sideways {
            self.act(if on {
                Action::FocusRight
            } else {
                Action::FocusLeft
            });
            return;
        }
        let dir = if on { 1 } else { -1 };
        if self.in_overview() {
            self.step_row(dir);
        } else {
            self.swipe_to_lane(self.lanes.at() as i32 + dir);
        }
    }

    /// A pinch: fingers together zooms out to every lane, apart goes into the island or the lane
    /// under them. `delta` is `NSEvent.magnification`.
    pub fn pinch(&mut self, pos: Point, delta: f32, phase: Phase) {
        match phase {
            Phase::Began => {
                self.finish_swipe();
                self.swipe.trail.clear();
                self.pinching = true;
            }
            Phase::Changed | Phase::Momentum | Phase::Wheel => {
                self.pinching = true;
                if delta > 0.0 && self.in_overview() && self.overview.value > 0.95 {
                    match self.hit(pos) {
                        Hit::Island { tile, .. } => self.focus_tile(tile),
                        Hit::Row(lane) | Hit::Label(lane) => self.act(Action::LaneById(lane)),
                        _ => false,
                    };
                }
                let v = self.overview.value - delta * 1.7;
                self.overview.value = rubber_in(v, 0.0, 1.0, 0.12);
                self.overview.velocity = 0.0;
                self.swipe.sample(self.now, self.overview.value);
            }
            Phase::Ended => self.finish_pinch(),
        }
    }

    /// The fingers left: rest at the end the pinch was heading for.
    pub fn finish_pinch(&mut self) {
        if !std::mem::take(&mut self.pinching) {
            return;
        }
        let speed = self.swipe.speed(self.now);
        self.swipe.trail.clear();
        let to = self.overview.value + speed * COAST;
        let out = if self.in_overview() {
            to > 0.72
        } else {
            to > 0.28
        };
        self.overview.velocity = speed.clamp(-8.0, 8.0);
        self.overview.to(out as u8 as f32);
        self.relayout(true);
    }
}
