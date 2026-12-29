//! Where a swipe to the side ends. The moment the fingers leave, the strip is sent to the stop
//! nearest to where their speed would carry it, on one spring that starts with that speed: it
//! coasts and settles in a single movement.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! The user: "i'm like only able to swipe sideways 1 pane at a time but i think we should make it possible to swipe more and then we smoothly do the snap thing when user stops scrolling basically so we come to the same stop points but it's more free to scroll around and not have to do 1 swipe at a time when u have lots of panes side by side". This replaces the rule of 2026-12-24 that a hard throw goes no further than the next island. What stays from then is "i need 1 unneeded swipe here in these steps when i go from most right to most left": every swipe that is meant brings another island into focus, the next one that is not whole in view yet or, with nothing left to slide to, the next one that is.

use super::input::Track;
use super::*;

/// The feel of it, all in one place. Points, seconds and points per second.
mod feel {
    /// A throw carries as far as its speed goes in this time. More flies further.
    pub const CARRY: f32 = 0.35;
    /// No throw counts as faster than this.
    pub const FASTEST: f32 = 12_000.0;
    /// Fingers faster than this as they leave throw the strip on.
    pub const FLICK: f32 = 350.0;
    /// Fingers that move this far mean it, also without a throw.
    pub const MEANT: f32 = 70.0;
    /// How firmly the coasting brakes. From 1 to 2 it only ever gets slower: 1 glides out longest.
    pub const BRAKE: f32 = 1.9;
    /// How firmly a light swipe is brought to its stop. More is a harder snap.
    pub const SETTLE: f32 = 10.0;
    /// A slow swipe with a long way to go is brought there about this fast, and never less firmly
    /// than `LONGEST`, which is what keeps the last bit of a long way from dragging on.
    pub const CRUISE: f32 = 3_200.0;
    pub const LONGEST: f32 = 5.4;
    /// How firmly either end of the strip stops a throw, and how far that can go past it.
    pub const END: f32 = 20.0;
    pub const END_GIVE: f32 = 50.0;
    /// Islands that come by under fingers faster than this are not woken.
    pub const TOO_FAST: f32 = 2_000.0;
}

/// The strip is on its way to where a swipe ends. The island it ends at has the focus from the
/// start, so that what is typed on the way goes there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coast {
    pub(crate) lane: LaneId,
    /// Known by itself, for its place changes when one opens or closes before it.
    pub(crate) to: TileId,
    /// 1 toward the end of the strip, -1 toward its start.
    way: f32,
}

/// Where a swipe counts from when that is not where the strip was sent last: the stop it was about
/// to pass when fingers caught it, or the one it left before a key moved the focus.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Base {
    tile: TileId,
    rest: f32,
}

impl Scene {
    /// The coasting, unless something else took the focus elsewhere meanwhile.
    fn coast_now(&self) -> Option<&Coast> {
        let lane = self.lanes.current()?;
        let to = lane.focused()?.id;
        let same = |c: &&Coast| c.lane == lane.id && c.to == to;
        self.coast.as_ref().filter(same)
    }

    /// The strip has not come to rest yet after a swipe to the side.
    pub fn coasting(&self) -> bool {
        self.coast_now().is_some()
    }

    /// Whether this island only comes by: it is not in view where the strip will settle, or the
    /// fingers are too fast to tell. Nobody has to wake it.
    pub fn comes_by(&self, tile: TileId) -> bool {
        if self.swipe.on_strip() {
            return self.fingers_fly();
        }
        let Some(coast) = self.coast_now() else {
            return false;
        };
        let Some(strip) = self.strips.get(&coast.lane) else {
            return false;
        };
        strip.layout.rect(tile).is_some_and(|r| {
            let x = r.x - strip.cam.target;
            x + r.w < 1.0 || x > self.view.w - 1.0
        })
    }

    pub(crate) fn fingers_fly(&self) -> bool {
        self.swipe.on_strip() && self.swipe.speed(self.now).abs() > feel::TOO_FAST
    }

    /// Something else moves the lanes from here on, and fingers that rest on a strip they caught take
    /// nothing of it back when they lift.
    pub(crate) fn end_coast(&mut self) {
        self.coast = None;
        self.swipe.caught = None;
        self.swipe.base = None;
    }

    /// Once per frame. Returns whether the strip was sent somewhere, which takes one more.
    pub(crate) fn coast_arrives(&mut self) -> bool {
        let Some(coast) = &self.coast else {
            return false;
        };
        let there = !self.swipe.strip_of(coast.lane)
            && self
                .strips
                .get(&coast.lane)
                .is_none_or(|strip| strip.cam.settled());
        let gone = self.coast_now().is_none();
        if there || gone {
            self.coast = None;
        }
        // Something was opened or picked while fingers rest on the strip they caught: it goes there.
        let sent = gone && self.swipe.caught.is_some();
        if sent {
            self.end_coast();
            self.relayout(true);
        }
        sent
    }

    /// Fingers came down while the strip coasts: it stands still under them. The next swipe counts
    /// from the stop it was about to pass.
    pub(crate) fn catch_strip(&mut self) -> Option<(LaneId, Base)> {
        let (id, way, landing) = self.coast_now().map(|c| (c.lane, c.way, c.to))?;
        let cam = &mut self.strips.get_mut(&id)?.cam;
        cam.velocity = 0.0;
        let (at, to) = (cam.value, cam.target);
        let layout = self.layout_of(id)?;
        let next = layout
            .columns
            .iter()
            .map(|c| (c.0, toward(layout, c.0, way)))
            .filter(|(_, stop)| stop * way > at * way && stop * way < to * way)
            .min_by(|a, b| (a.1 * way).total_cmp(&(b.1 * way)));
        let next = next.and_then(|(col, rest)| {
            let tile = self.lanes.get(id)?.columns.get(col)?.tiles.first()?.id;
            Some(Base { tile, rest })
        });
        let landing = Base {
            tile: landing,
            rest: to,
        };
        Some((id, next.unwrap_or(landing)))
    }

    /// Where the fingers hold it, the strip is nearest to this stop. Where two islands share one, the
    /// one it was going to has it.
    fn nearest_stop(&self, id: LaneId) -> Option<(usize, f32)> {
        let layout = self.layout_of(id)?;
        let at = self.strips.get(&id)?.cam.value;
        let way = self.coast_now().map_or(1.0, |c| c.way);
        let going = self.base_of(id)?.0;
        let stops = layout.columns.iter().flat_map(|c| {
            [way, -way].map(|way| {
                let stop = toward(layout, c.0, way);
                // Too little to matter between two stops that differ.
                let other = if going == c.0 { 0.0 } else { 0.1 };
                (c.0, stop, (stop - at).abs() + other)
            })
        });
        let near = stops.min_by(|a, b| a.2.total_cmp(&b.2))?;
        Some((near.0, near.1))
    }

    /// The column a swipe counts from, and where the strip rested there.
    fn base_of(&self, id: LaneId) -> Option<(usize, f32)> {
        let lane = self.lanes.get(id)?;
        let given = self.swipe.base.and_then(|base| {
            let has = |column: &Column| column.tiles.iter().any(|tile| tile.id == base.tile);
            Some((lane.columns.iter().position(has)?, base.rest))
        });
        given.or_else(|| Some((lane.focus.col, self.strips.get(&id)?.cam.target)))
    }

    /// The fingers left without a swipe: the strip settles at the stop nearest to where they held it.
    /// Something picked meanwhile has it instead.
    pub(crate) fn let_strip_go(&mut self, id: LaneId) {
        if self.coast_now().is_none() {
            self.end_coast();
            self.relayout(true);
        } else if let Some((col, stop)) = self.nearest_stop(id) {
            self.send_strip(id, col, stop, 0.0);
        }
    }

    /// A press while the strip coasts stops it.
    pub fn stop_coasting(&mut self) {
        if !self.swiping()
            && let Some((id, base)) = self.catch_strip()
        {
            self.swipe.base = Some(base);
            self.let_strip_go(id);
            self.swipe.base = None;
        }
    }

    /// A key while two fingers hold or move the strip: the focus goes to the island it would stop at
    /// if they left now, for the one that had it can be out of sight. Returns whether it moved.
    pub fn focus_where_it_stops(&mut self) -> bool {
        if self.in_overview() {
            return false;
        }
        let (id, stop) = match (self.swipe.caught, &self.swipe.track) {
            (Some(id), _) => (id, self.nearest_stop(id)),
            (None, Track::Strip { lane, from, raw }) => {
                let speed = self.swipe.speed(self.now);
                (*lane, self.landing(*lane, *from, *raw, speed))
            }
            _ => return false,
        };
        let (Some((col, _)), Some(lane), Some(strip)) =
            (stop, self.lanes.get(id), self.strips.get(&id))
        else {
            return false;
        };
        if lane.focus.col == col {
            return false;
        }
        let tile = lane.focused().map(|tile| tile.id);
        let rest = strip.cam.target;
        self.swipe.base = self
            .swipe
            .base
            .or_else(|| tile.map(|tile| Base { tile, rest }));
        let to = self.focus_column(id, col);
        if let (Some(coast), Some(to)) = (&mut self.coast, to) {
            coast.to = to;
        }
        self.refocus();
        true
    }

    /// The fingers left at `raw`, `speed` fast. The swipe began at `from`.
    pub(crate) fn land_strip(&mut self, id: LaneId, from: f32, raw: f32, speed: f32) {
        if let Some((col, stop)) = self.landing(id, from, raw, speed) {
            self.send_strip(id, col, stop, speed);
        }
    }

    /// Where the strip stops when the fingers leave it like this: the column, and its stop.
    fn landing(&self, id: LaneId, from: f32, raw: f32, speed: f32) -> Option<(usize, f32)> {
        let layout = self.layout_of(id)?;
        let (focus, rest) = self.base_of(id)?;
        let speed = speed.clamp(-feel::FASTEST, feel::FASTEST);
        let (moved, end) = (raw - from, raw + speed * feel::CARRY);
        let thrown = speed.abs() > feel::FLICK;
        let far = moved.abs() > feel::MEANT;
        // Caught between two stops, it did not begin at one.
        let caught = (from - rest).abs() > 1.0;
        let back = (focus, layout.cam_for(focus, rest));
        if !thrown && !far {
            return if caught {
                self.nearest_stop(id)
            } else {
                Some(back)
            };
        }
        let way = if thrown { speed } else { moved }.signum();
        // Fingers that went one way and threw it back the other, or let go of what they caught: any
        // stop will do.
        let any = if thrown {
            far && moved * way < 0.0
        } else {
            caught
        };
        let mut ahead: Vec<(usize, f32)> = layout
            .columns
            .iter()
            .filter(|c| any || (c.0 as f32 - focus as f32) * way > 0.0)
            .map(|c| {
                let stop = match any {
                    true => toward(layout, c.0, way),
                    false => layout.cam_for(c.0, rest),
                };
                (c.0, stop)
            })
            .collect();
        if way < 0.0 {
            ahead.reverse();
        }
        // The first one that is not whole in view yet, and none a throw would have to go back to.
        let slides = |c: &(usize, f32)| any || (c.1 - rest).abs() > 1.0;
        let onward = |c: &(usize, f32)| !thrown || c.1 * way > raw * way - 1.0;
        let first = ahead.iter().position(slides);
        let least = first.map(|first| {
            let on = ahead[first..].iter().position(onward);
            on.map_or(ahead.len() - 1, |on| first + on)
        });
        let to = match least {
            Some(least) => ahead[least..]
                .iter()
                .min_by(|a, b| (a.1 - end).abs().total_cmp(&(b.1 - end).abs())),
            // With the focus nowhere it does not walk, only the strip slides.
            None => ahead.first().filter(|_| !self.unfocused),
        };
        Some(to.copied().unwrap_or(back))
    }

    /// Off to `stop`, where column `col` has the focus, `speed` fast as it starts.
    fn send_strip(&mut self, id: LaneId, col: usize, stop: f32, speed: f32) {
        let way = match self.strips.get(&id) {
            Some(strip) if stop < strip.cam.value => -1.0,
            _ => 1.0,
        };
        let speed = speed.clamp(-feel::FASTEST, feel::FASTEST);
        let to = self.focus_column(id, col);
        self.coast = to.map(|to| Coast { lane: id, to, way });
        // As fast as the fingers were, however fast the panels are set to move.
        let pace = self.pace.max(0.01);
        if let Some(strip) = self.strips.get_mut(&id) {
            let cam = &mut strip.cam;
            let max = strip.layout.max_cam;
            // Past an end the strip gave way to the fingers less and less, and only comes back. One
            // that got its swipe late is still at the end.
            let past = (cam.value <= 0.0 && speed < 0.0) || (cam.value >= max && speed > 0.0);
            let speed = if past { 0.0 } else { speed };
            let left = (stop - cam.value).abs().max(1.0);
            let on = (speed * way).max(0.0);
            let at_end = (stop <= 0.0 && way < 0.0) || (stop >= max && way > 0.0);
            let gentle = feel::CRUISE * std::f32::consts::E / left;
            let gentle = gentle.clamp(feel::LONGEST, feel::SETTLE);
            let firm = (feel::BRAKE * on / left).max(gentle);
            let (firm, speed) = if at_end && firm > feel::END {
                let most = feel::END * (left + feel::END_GIVE * std::f32::consts::E);
                (feel::END, speed.clamp(-most, most))
            } else {
                (firm, speed)
            };
            cam.to(stop);
            cam.velocity = speed / pace;
            cam.params = Params {
                response: std::f32::consts::TAU * pace / firm,
                damping: 1.0,
            };
        }
        self.relayout(true);
    }

    /// The lane's focus goes to this column, to the island of it that had it last.
    fn focus_column(&mut self, id: LaneId, col: usize) -> Option<TileId> {
        let lane = self.lanes.get_mut(id)?;
        if lane.focus.col != col {
            lane.focus.col = col;
            lane.clamp_focus();
        }
        lane.focused().map(|tile| tile.id)
    }
}

/// Where the strip rests when it shows column `index` coming from the other side.
fn toward(layout: &LaneLayout, index: usize, way: f32) -> f32 {
    layout.cam_for(index, if way > 0.0 { 0.0 } else { layout.max_cam })
}
