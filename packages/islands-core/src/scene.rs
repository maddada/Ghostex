//! The lanes in motion. The app feeds them input and time, and draws what `frame()` says.
//!
//! Lanes are stacked top to bottom and one fills the view; zoomed out (`overview`) all of them show.
//!
//! Coordinates are points of the stage, the part of the window the lanes are drawn in, with y down.
//! Scroll deltas say how far the content moves, as `NSEvent.scrollingDeltaX/Y` do.

mod back;
mod beside;
mod coast;
mod drag;
mod edit;
mod follow;
mod frame;
mod input;
mod overview;

pub use back::*;
pub use drag::*;
pub use follow::*;
pub use frame::*;
pub use input::*;
use overview::LaneMap;

use crate::geom::*;
use crate::layout::{LaneLayout, lane_layout, weight};
use crate::metrics::*;
use crate::model::*;
use crate::spring::{FADE, GEOM, GLIDE, MAKE_ROOM, Pace, Params, Spring, TRAVEL};
use coast::Coast;
use std::collections::HashMap;

/// The strip never gets narrower than this.
const VIEW_MIN: f32 = 420.0;
/// How far ahead of a growing island its web page is laid out, in seconds: about what the page takes
/// to draw itself, so its edge is never seen coming after the island's.
const PAGE_AHEAD: f32 = 1.0 / 30.0;

/// How islands get to their new places.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Motion {
    Glide,
    /// Glued to the edge or the gap being dragged; motion under way goes on.
    Follow,
    /// A window resize that lays the lane out anew, or the sidebar that opens or closes: the widths
    /// glide, the rest follows.
    Reflow,
    /// The view got this much wider or narrower: each lane follows, or reflows.
    Window(f32),
}

pub(crate) struct TileAnim {
    x: Spring,
    y: Spring,
    w: Spring,
    h: Spring,
    opacity: Spring,
    focus: Spring,
    /// Its place in the lane, for the extra room between islands when zoomed out: how many
    /// columns come before it, and which part of its stack is above it and gone from its height.
    nth: Spring,
    above: Spring,
    cut: Spring,
    /// The size its content is laid out at (`IslandFrame::content`).
    held: Size,
    /// It is new and still grows out of its place, with its content at its last size.
    new: bool,
    /// See `IslandFrame::resizes`.
    resizes: bool,
}

impl TileAnim {
    fn at(r: Rect, opacity: f32) -> Self {
        Self {
            x: Spring::new(r.x, GEOM),
            y: Spring::new(r.y, GEOM),
            w: Spring::new(r.w, GEOM),
            h: Spring::new(r.h, GEOM),
            opacity: Spring::unit(opacity, FADE),
            focus: Spring::unit(0.0, FADE),
            nth: Spring::unit(0.0, GEOM),
            above: Spring::unit(0.0, GEOM),
            cut: Spring::unit(0.0, GEOM),
            held: r.size(),
            new: false,
            resizes: false,
        }
    }

    fn rect(&self) -> Rect {
        Rect::new(self.x.value, self.y.value, self.w.value, self.h.value)
    }

    fn go(&mut self, r: Rect, how: Motion, pace: Pace) {
        self.x.params = pace.params;
        self.y.params = pace.params;
        self.w.params = pace.params;
        self.h.params = pace.params;
        let across = |s: &mut Spring, to| {
            if how == Motion::Follow {
                s.follow(to)
            } else {
                s.set_off(to, pace.push)
            }
        };
        across(&mut self.x, r.x);
        across(&mut self.w, r.w);
        if how == Motion::Glide {
            self.y.set_off(r.y, pace.push);
            self.h.set_off(r.h, pace.push);
        } else {
            self.y.follow(r.y);
            self.h.follow(r.h);
            // A window that shrinks a lot in one step leaves nothing of an island that was still
            // small on its way.
            for s in [&mut self.w, &mut self.h] {
                let least = s.target.min(60.0);
                if s.value < least {
                    s.value = least;
                    s.velocity = 0.0;
                }
            }
        }
    }

    fn place(&mut self, (nth, row, rows): (usize, usize, usize), glide: Option<Pace>) {
        let rows = rows as f32;
        for (s, to) in [
            (&mut self.nth, nth as f32),
            (&mut self.above, row as f32 / rows),
            (&mut self.cut, (rows - 1.0) / rows),
        ] {
            match glide {
                Some(pace) => {
                    s.params = pace.params;
                    s.set_off(to, pace.push);
                }
                None => s.snap(to),
            }
        }
    }

    /// Its rect with this much more room between the islands of the lane.
    fn spread(&self, room: f32) -> Rect {
        let r = self.rect();
        Rect::new(
            r.x + self.nth.value * room,
            r.y + self.above.value * room,
            r.w,
            r.h - self.cut.value * room,
        )
    }

    fn settled(&self) -> bool {
        let springs = [
            &self.x,
            &self.y,
            &self.w,
            &self.h,
            &self.nth,
            &self.above,
            &self.cut,
        ];
        springs.iter().all(|s| s.settled())
    }

    fn step(&mut self, dt: f32) -> bool {
        let moving = [
            &mut self.x,
            &mut self.y,
            &mut self.w,
            &mut self.h,
            &mut self.nth,
            &mut self.above,
            &mut self.cut,
        ]
        .into_iter()
        .fold(false, |m, s| s.step(dt) | m);
        moving | self.opacity.step(dt) | self.focus.step(dt)
    }

    /// Chats are centred text and always take the final size.
    ///
    /// On the way to a place the island stays in (`for_good`), a terminal takes it at once as well,
    /// and a web page has the size the island has in each frame, as while a gap is dragged.
    /// Otherwise, while something is held and the next step may send it elsewhere, growing content
    /// gets its final size at once and shrinking content keeps its size until the island has settled.
    ///
    /// CDXC:Islands 2027-01-01 WHY:
    /// All of them used to go that second way. A terminal and a page then took their size when Fill the window was long over, and everything in them shifted once more.
    fn hold(&mut self, kind: ContentKind, for_good: bool) {
        let there = self.w.settled() && self.h.settled();
        self.new &= !there;
        self.resizes = for_good && !there && !self.new;
        let (page, holds) = match kind {
            ContentKind::Page => (true, true),
            ContentKind::View => (true, false),
            ContentKind::Terminal => (false, true),
            ContentKind::Chat => (false, false),
        };
        let resizes = self.resizes;
        let one = |s: &Spring, held: f32| {
            if s.settled() {
                s.target
            } else if resizes && page {
                let mut soon = *s;
                if s.target > s.value {
                    soon.step(PAGE_AHEAD);
                }
                soon.value.round()
            } else if resizes || !holds || s.target >= held {
                s.target
            } else {
                held
            }
        };
        self.held = Size {
            w: one(&self.w, self.held.w),
            h: one(&self.h, self.held.h),
        };
    }
}

pub(crate) struct Closing {
    lane: LaneId,
    /// Where that lane was, in case it went along with its last island.
    map: LaneMap,
    tile: Tile,
    anim: TileAnim,
}

/// One lane in motion.
pub(crate) struct LaneAnim {
    pub(crate) layout: LaneLayout,
    /// How far its strip is scrolled.
    pub(crate) cam: Spring,
    /// How many lanes are above it.
    rank: Spring,
    /// Where on the stage its strip starts when zoomed out.
    far: (Spring, Spring),
}

/// On the way to a lane that is not the next one, those between are left out: the lane that was in
/// view stands right beside it.
struct Jump {
    from: LaneId,
    beside: usize,
}

/// The lane that came into view a moment ago.
struct Arrived {
    lane: LaneId,
    until: f64,
    opacity: Spring,
}

pub struct Scene {
    pub lanes: Lanes,
    /// Things go to their places at once instead of gliding there.
    pub reduce_motion: bool,
    /// How high an island's bar is: `HEADER_H` at the zoom the bars are drawn at.
    pub header: f32,
    /// The stage, and the part of it the strip rests in: islands on the way out show between the
    /// two on the right, and are cut round at the view's left edge.
    pub(crate) stage: Size,
    pub(crate) view: Rect,
    pub(crate) now: f64,
    pub(crate) tiles: HashMap<TileId, TileAnim>,
    pub(crate) strips: HashMap<LaneId, LaneAnim>,
    /// Which lane is in view, by its place; between two numbers while they slide.
    pub(crate) lane_pos: Spring,
    /// 0 is one lane, 1 all of them.
    pub(crate) overview: Spring,
    /// How small the lanes are when zoomed out.
    far_scale: Spring,
    jump: Option<Jump>,
    pub(crate) pinching: bool,
    /// Nothing has the keyboard: the ground was clicked, or lanes were swiped through with nothing
    /// focused. Up and down on the trackpad then changes lanes from anywhere.
    pub(crate) unfocused: bool,
    arrived: Option<Arrived>,
    pub(crate) closing: Vec<Closing>,
    pub(crate) drag: Option<Drag>,
    /// Where the bars show their tabs (`set_tab_spots`).
    pub(crate) tab_spots: HashMap<TileId, Vec<TabSpot>>,
    pub(crate) resize: Option<Resize>,
    /// The widths and shares before the gap was taken, to go back to.
    pub(crate) resize_before: Vec<(TileId, Width, f32)>,
    /// The gap being held has moved, so letting go is not a click.
    pub(crate) resized: bool,
    /// The last click on a gap took the focus away.
    pub(crate) gap_blurred: bool,
    pub(crate) swipe: Swipe,
    pub(crate) coast: Option<Coast>,
    /// What the user took to another lane (`take_moved`).
    pub(crate) moved: Vec<ContentId>,
    /// Where things stood in the lanes they were taken out of (`note_left`).
    pub(crate) left: Vec<Was>,
    /// The stage has a size and the islands are in it.
    started: bool,
    /// Something was on its way at the last tick.
    moving: bool,
    /// How much faster than real time everything runs: Settings' speed of the panels, which move
    /// with the strip.
    pub pace: f32,
    /// How wide the sidebar beside the stage is, on the islands' clock: the strip and the sidebar's
    /// edge then keep their distance, and the strip's far end stands still, on every frame.
    side: Spring,
    /// The view is about to change because the sidebar went on its way (`side_to`).
    side_sent: bool,
}

/// How long the name of a lane shows after going there, in seconds.
const ARRIVAL: f64 = 0.9;

impl Scene {
    pub fn new(lanes: Lanes) -> Self {
        let at = lanes.at() as f32;
        Self {
            lanes,
            reduce_motion: false,
            header: HEADER_H,
            stage: Size::default(),
            view: Rect::default(),
            now: 0.0,
            tiles: HashMap::new(),
            strips: HashMap::new(),
            lane_pos: Spring::unit(at, TRAVEL),
            overview: Spring::unit(0.0, TRAVEL),
            far_scale: Spring::unit(1.0, GEOM),
            jump: None,
            pinching: false,
            unfocused: false,
            arrived: None,
            closing: Vec::new(),
            drag: None,
            tab_spots: HashMap::new(),
            resize: None,
            resize_before: Vec::new(),
            resized: false,
            gap_blurred: false,
            swipe: Swipe::default(),
            coast: None,
            moved: Vec::new(),
            left: Vec::new(),
            started: false,
            moving: false,
            pace: 1.0,
            side: Spring::new(0.0, GEOM),
            side_sent: false,
        }
    }

    /// The sidebar's width, as it is now and where it goes.
    pub fn side(&self) -> Spring {
        self.side
    }

    /// The sidebar opens or closes: it goes to this width, and with the next `set_area`, which says
    /// where the strip will rest, the islands go there on the same spring. They are laid out for
    /// that place once, before they move.
    pub fn side_to(&mut self, width: f32) {
        if self.side.target != width {
            self.side.to(width);
            self.side_sent = true;
        }
    }

    /// The sidebar has another width without opening or closing: its edge is dragged, or nothing
    /// moves. What is on its way goes on.
    pub fn side_at(&mut self, width: f32) {
        self.side.follow(width);
        self.side_sent = false;
    }

    /// The stage's size and the strip's area in it. A resize follows the pointer directly, without
    /// springs, except where a lane lays itself out anew (islands stop fitting side by side): that
    /// change is a motion.
    pub fn set_area(&mut self, stage: Size, view: Rect) {
        let view = Rect {
            w: view.w.max(VIEW_MIN),
            h: view.h.max(200.0),
            ..view
        };
        if self.started && self.stage == stage && self.view == view {
            return;
        }
        let by = (view.w - self.view.w).abs();
        self.stage = stage;
        self.view = view;
        let sent = std::mem::take(&mut self.side_sent);
        // The window opens with everything in its place.
        self.lay_out(if !self.started {
            Motion::Follow
        } else if sent {
            Motion::Reflow
        } else {
            Motion::Window(by)
        });
        self.started = true;
    }

    pub fn view(&self) -> Rect {
        self.view
    }

    /// Zoomed out, or on the way there.
    pub fn in_overview(&self) -> bool {
        self.overview.target > 0.5
    }

    /// Anywhere but in a lane at its real size, also on the way out of the overview.
    pub fn away_from_lane(&self) -> bool {
        self.in_overview() || self.pinching || self.overview.value != 0.0
    }

    /// The island the keyboard belongs to; `None` while the overview has it, or nothing does.
    pub fn focused(&self) -> Option<&Tile> {
        if self.unfocused || self.in_overview() {
            return None;
        }
        self.lanes.current()?.focused()
    }

    /// The spring that takes the user to where they go: the lanes' between two of them, else the
    /// strip's. With neither on its way it is one at rest, as the islands move.
    pub fn travel(&self) -> Spring {
        if !self.swipe.on_lanes() && !self.lane_pos.settled() {
            return self.lane_pos;
        }
        let lane = self.lanes.current().map(|lane| lane.id);
        let strip = lane.filter(|id| !self.swipe.strip_of(*id));
        strip
            .and_then(|id| self.strips.get(&id))
            .map(|strip| strip.cam)
            .filter(|cam| !cam.settled())
            .unwrap_or_else(|| Spring::new(0.0, GEOM))
    }

    /// Fingers are zooming right now.
    pub fn pinching(&self) -> bool {
        self.pinching
    }

    /// A click on empty ground: nothing has the focus any more.
    pub fn blur(&mut self) {
        if !self.in_overview() && !self.unfocused {
            self.unfocused = true;
            self.refocus();
        }
    }

    /// The focus goes back to the lane's last island. Returns whether it had let go of it.
    pub fn unblur(&mut self) -> bool {
        let was = std::mem::take(&mut self.unfocused);
        if was {
            self.refocus();
        }
        was
    }

    /// Works out where everything rests now, and sends it there (or, while a gap is dragged, puts
    /// it there).
    pub(crate) fn relayout(&mut self, glide: bool) {
        self.lay_out(if glide { Motion::Glide } else { Motion::Follow });
    }

    fn lay_out(&mut self, how: Motion) {
        let glide = how == Motion::Glide && self.started;
        let current = self.lanes.at();
        let for_good = self.goes_for_good();
        // While an island is picked up the others close ranks behind it, from rest: they come from
        // so far that a push would make them jump.
        let held = |d: &Drag| d.active && (d.lift.value > 0.0 || d.lifted_tile().is_none());
        let pace = match self.drag.as_ref().is_some_and(held) {
            true => MAKE_ROOM,
            false => GLIDE,
        };
        for (rank, lane) in self.lanes.list_mut().iter_mut().enumerate() {
            // Something opened in it.
            let empty = lane.tiles().next().is_none();
            lane.kept &= empty;
            let columns = lane.columns.len();
            for column in &mut lane.columns {
                column.held = column.held.filter(|(_, with)| *with == columns);
            }
            let skip = self.drag.as_ref().and_then(|d| d.lifted_tile());
            let drop = self.drag.as_ref().and_then(|d| match d.drop {
                Some((id, drop)) if id == lane.id => Some(drop),
                _ => None,
            });
            let layout = lane_layout(lane, self.view.size(), drop, skip);
            let old = self.strips.get(&lane.id);
            let cam = match (old, how) {
                (Some(old), Motion::Window(_) | Motion::Reflow) => {
                    layout.cam_from(&old.layout, old.cam.target)
                }
                (Some(old), _) => old.cam.target,
                (None, _) => lane.scroll,
            };
            // A gap being dragged stays under the pointer.
            let held = self.resize.and_then(|r| r.cam());
            let sideways = match how {
                Motion::Window(by) if old.is_some_and(|old| old.layout.reflows(&layout, by)) => {
                    Motion::Reflow
                }
                Motion::Window(_) => Motion::Follow,
                how => how,
            };
            let strip = self.strips.entry(lane.id).or_insert_with(|| LaneAnim {
                layout: LaneLayout::default(),
                cam: Spring::new(lane.scroll, GEOM),
                rank: Spring::unit(rank as f32, TRAVEL),
                far: (Spring::new(f32::NAN, GEOM), Spring::new(f32::NAN, GEOM)),
            });
            if glide {
                strip.rank.to(rank as f32);
            } else {
                strip.rank.follow(rank as f32);
            }
            if !self.swipe.strip_of(lane.id) {
                let to = if self.drag.is_some() {
                    cam.clamp(0.0, layout.max_cam)
                } else if let Some(held) = held.filter(|_| rank == current) {
                    held.clamp(0.0, layout.max_cam)
                } else {
                    layout.cam_for(lane.focus.col, cam)
                };
                // Coasting stays as soft when one opens or closes on the way.
                let to_tile = lane.focused().map(|tile| tile.id);
                let coasts = |c: &Coast| c.lane == lane.id && Some(c.to) == to_tile;
                if !self.coast.as_ref().is_some_and(coasts) {
                    strip.cam.params = pace.params;
                }
                // A lane out of sight has no reason to be on its way.
                if sideways == Motion::Follow || (rank != current && self.overview.value == 0.0) {
                    strip.cam.follow(to)
                } else {
                    strip.cam.set_off(to, pace.push)
                }
                lane.scroll = to;
            }
            for tile in lane.tiles() {
                let Some(rect) = layout.rect(tile.id) else {
                    continue;
                };
                let known = self.tiles.contains_key(&tile.id);
                let anim = self.tiles.entry(tile.id).or_insert_with(|| {
                    if !glide {
                        return TileAnim::at(rect, 1.0);
                    }
                    // A new island grows out of its place while the others part.
                    let from = Rect::new(
                        rect.x + rect.w * 0.04,
                        rect.y + rect.h * 0.03,
                        rect.w * 0.92,
                        rect.h * 0.94,
                    );
                    let mut anim = TileAnim::at(from, 0.0);
                    anim.held = rect.size();
                    anim.new = true;
                    anim.opacity.to(1.0);
                    anim
                });
                anim.go(rect, sideways, pace);
                if let Some(place) = layout.place(tile.id) {
                    anim.place(place, (glide && known).then_some(pace));
                }
                anim.hold(tile.content().kind, for_good);
            }
            strip.layout = layout;
        }
        let lanes = &self.lanes;
        self.strips.retain(|id, _| lanes.get(*id).is_some());
        self.tiles.retain(|id, _| lanes.tile(*id).is_some());
        if !self.swipe.on_lanes() {
            let at = self.lanes.at() as f32;
            if glide {
                self.lane_pos.to(at);
            } else {
                self.lane_pos.follow(at);
            }
        }
        self.lay_out_overview(how);
        self.refocus();
    }

    /// Points the focus highlight at the focused island; in the overview the keys walk it.
    fn refocus(&mut self) {
        let focused = (!self.unfocused || self.in_overview())
            .then(|| self.lanes.current()?.focused().map(|t| t.id))
            .flatten();
        for (id, anim) in &mut self.tiles {
            anim.focus.to((Some(*id) == focused) as u8 as f32);
        }
    }

    /// Shows the lane's name for a moment. An ungrouped chat says what it is in its bar.
    pub(crate) fn arrive(&mut self) {
        let Some(lane) = self.lanes.current().filter(|l| !l.ungrouped) else {
            self.arrived = None;
            return;
        };
        let lane = lane.id;
        let mut opacity = self
            .arrived
            .take()
            .map_or(Spring::unit(0.0, FADE), |a| a.opacity);
        opacity.to(1.0);
        self.arrived = Some(Arrived {
            lane,
            until: self.now + ARRIVAL,
            opacity,
        });
    }

    /// Seconds until something happens by itself although nothing moves: call `tick` then.
    pub fn wakes_in(&self) -> Option<f64> {
        let arrived = self.arrived.as_ref()?;
        (arrived.opacity.target > 0.0).then_some((arrived.until - self.now).max(0.0))
    }

    /// Moves everything on to `now`, in seconds. Returns whether something still moves, so that
    /// another frame is needed after this one.
    pub fn tick(&mut self, now: f64) -> bool {
        let real = (now - self.now).max(0.0);
        self.now = now;
        // After a pause (nothing moved, so nothing was drawn) the first step is at most one frame
        // long. Under way every step takes the time it took, so a slow frame skips ahead and never
        // stretches the motion.
        let dt = if self.moving {
            real as f32
        } else {
            real.min(1.0 / 60.0) as f32
        };
        let mut moving = self.autoscroll(dt);
        // The springs are exact for any step: a long one ends where they were going.
        let dt = if self.reduce_motion {
            10.0
        } else {
            dt * self.pace
        };
        moving |= self.side.step(dt);
        if !self.swipe.on_lanes() {
            moving |= self.lane_pos.step(dt);
        }
        if !self.pinching {
            moving |= self.overview.step(dt);
        }
        if self.lane_pos.settled() || self.swipe.on_lanes() || self.overview.value != 0.0 {
            self.jump = None;
        }
        moving |= self.far_scale.step(dt);
        for (id, strip) in &mut self.strips {
            moving |= strip.rank.step(dt);
            moving |= strip.far.0.step(dt) | strip.far.1.step(dt);
            if !self.swipe.strip_of(*id) {
                moving |= strip.cam.step(dt);
            }
        }
        moving |= self.waits_for_page();
        moving |= self.catch_up_with_fingers(dt);
        // Fingers that stop fast ones let what is under them wake, which takes one more frame.
        moving |= self.fingers_fly();
        moving |= self.coast_arrives();
        let for_good = self.goes_for_good();
        for tile in self.lanes.list().iter().flat_map(|l| l.tiles()) {
            if let Some(anim) = self.tiles.get_mut(&tile.id) {
                moving |= anim.step(dt);
                anim.hold(tile.content().kind, for_good);
            }
        }
        self.closing.retain_mut(|c| {
            c.anim.step(dt);
            c.anim.opacity.value > 0.01
        });
        moving |= !self.closing.is_empty();
        if let Some(drag) = &mut self.drag {
            moving |= drag.lift.step(dt);
        }
        if let Some(arrived) = &mut self.arrived {
            if now >= arrived.until {
                arrived.opacity.to(0.0);
            }
            moving |= arrived.opacity.step(dt);
            if arrived.opacity.target == 0.0 && arrived.opacity.settled() {
                self.arrived = None;
            }
        }
        self.moving = moving;
        moving
    }

    /// The islands are under fingers, on their way somewhere or zoomed out: what they show may not
    /// settle into its place yet.
    pub fn sliding(&self) -> bool {
        self.swipe.on_strip()
            || self.swipe.on_lanes()
            || self.pinching
            || self.overview.value != 0.0
            || self.dragging()
            || self.gliding()
    }

    /// Nothing is held that could send the islands elsewhere with its next step, and they are not
    /// small.
    fn goes_for_good(&self) -> bool {
        !self.swipe.on_strip()
            && !self.swipe.on_lanes()
            && !self.away_from_lane()
            && self.drag.is_none()
            && !self.resizing()
    }

    /// Something is held or on its way, so the lanes had better not change now. Zoomed out and at
    /// rest they may.
    pub fn under_way(&self) -> bool {
        self.swipe.on_strip()
            || self.swipe.on_lanes()
            || self.pinching
            || self.drag.is_some()
            || self.resizing()
            || self.gliding()
    }

    /// Something is on its way to its place by itself, so it needs frames without any input.
    pub fn gliding(&self) -> bool {
        self.waits_for_page()
            || !self.side.settled()
            || (!self.swipe.on_lanes() && !self.lane_pos.settled())
            || (!self.pinching && !self.overview.settled())
            || !self.far_scale.settled()
            || self.strips.iter().any(|(id, strip)| {
                !strip.rank.settled()
                    || !strip.far.0.settled()
                    || !strip.far.1.settled()
                    || (!self.swipe.strip_of(*id) && !strip.cam.settled())
            })
            || self.tiles.values().any(|a| !a.settled())
    }
}
