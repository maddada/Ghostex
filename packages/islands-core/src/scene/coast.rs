//! Where a swipe to the side ends. The moment the fingers leave, the strip is sent to the stop
//! nearest to where their speed would carry it, on one spring that starts with that speed: it
//! coasts and settles in a single movement.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! The user: "i'm like only able to swipe sideways 1 pane at a time but i think we should make it possible to swipe more and then we smoothly do the snap thing when user stops scrolling basically so we come to the same stop points but it's more free to scroll around and not have to do 1 swipe at a time when u have lots of panes side by side". This replaces the rule of 2026-12-24 that a hard throw goes no further than the next island. What stays from then is "i need 1 unneeded swipe here in these steps when i go from most right to most left": every swipe that is meant brings another island into focus, the next one that is not whole in view yet or, with nothing left to slide to, the next one that is.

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
    /// This near and this slow it has as good as arrived: the island gets the focus, so that what is
    /// typed next goes there.
    pub const NEAR: f32 = 12.0;
    pub const SLOW: f32 = 150.0;
    /// Islands that come by under fingers faster than this are not woken.
    pub const TOO_FAST: f32 = 2_000.0;
}

/// The strip is on its way to where a swipe ends. The lane's focus is there already; until the strip
/// is too, the island that had the keyboard keeps it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Coast {
    lane: LaneId,
    keeps: TileId,
    to: Focus,
    /// 1 toward the end of the strip, -1 toward its start.
    way: f32,
}

impl Scene {
    /// The coasting, unless something else took the focus elsewhere meanwhile.
    fn coast_now(&self) -> Option<&Coast> {
        let lane = self.lanes.current()?;
        let same = |c: &&Coast| c.lane == lane.id && c.to == lane.focus;
        self.coast.as_ref().filter(same)
    }

    /// The strip has not come to rest yet after a swipe to the side.
    pub fn coasting(&self) -> bool {
        self.coast_now().is_some()
    }

    /// What has the keyboard until the strip settles.
    pub(crate) fn keeps_focus(&self) -> Option<&Tile> {
        self.lanes.tile(self.coast_now()?.keeps)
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

    /// Something else moves the lanes from here on: the focus is where the strip was going.
    pub fn end_coast(&mut self) {
        self.coast = None;
    }

    /// Once per frame: the island in view gets the focus when the strip has settled.
    pub(crate) fn coast_arrives(&mut self) {
        let Some(coast) = &self.coast else {
            return;
        };
        let gone = self.coast_now().is_none();
        let there = !self.swipe.strip_of(coast.lane)
            && self.strips.get(&coast.lane).is_none_or(|strip| {
                let left = (strip.cam.value - strip.cam.target).abs();
                left < feel::NEAR && strip.cam.velocity.abs() < feel::SLOW
            });
        if gone || there {
            self.coast = None;
            self.refocus();
        }
    }

    /// Fingers came down while the strip coasts: it stands still under them. The next swipe counts
    /// from the stop it was about to pass.
    pub(crate) fn catch_strip(&mut self) -> Option<LaneId> {
        let (id, way) = self.coast_now().map(|c| (c.lane, c.way))?;
        let layout = self.layout_of(id)?;
        let stops = layout.columns.iter();
        let stops: Vec<_> = stops.map(|c| (c.0, toward(layout, c.0, way))).collect();
        let focus = self.lanes.get(id)?.focus;
        let cam = &mut self.strips.get_mut(&id)?.cam;
        cam.velocity = 0.0;
        let (at, to) = (cam.value, cam.target);
        let next = stops
            .into_iter()
            .filter(|(_, stop)| stop * way > at * way && stop * way <= to * way)
            .min_by(|a, b| (a.1 * way).total_cmp(&(b.1 * way)));
        if let Some((col, stop)) = next.filter(|next| next.0 != focus.col) {
            cam.to(stop);
            self.coast_to(id, col, way);
        }
        Some(id)
    }

    /// The fingers left without a swipe: the strip settles at the stop nearest to where they held it.
    /// Where two islands share one, the one it was going to has it.
    pub(crate) fn let_strip_go(&mut self, id: LaneId) {
        let Some((layout, strip)) = self.layout_of(id).zip(self.strips.get(&id)) else {
            return;
        };
        let at = strip.cam.value;
        let way = self.coast_now().map_or(1.0, |c| c.way);
        let going = self.lanes.get(id).map(|lane| lane.focus.col);
        let stops = layout.columns.iter().flat_map(|c| {
            [way, -way].map(|way| {
                let stop = toward(layout, c.0, way);
                // Too little to matter between two stops that differ.
                let other = if going == Some(c.0) { 0.0 } else { 0.1 };
                (c.0, stop, (stop - at).abs() + other)
            })
        });
        let near = stops.min_by(|a, b| a.2.total_cmp(&b.2));
        if let Some((col, stop, _)) = near {
            self.send_strip(id, col, stop, 0.0);
        }
    }

    /// A press while the strip coasts stops it.
    pub fn stop_coasting(&mut self) {
        if !self.swiping()
            && let Some(id) = self.catch_strip()
        {
            self.let_strip_go(id);
        }
    }

    /// A key takes over while the strip coasts: it counts from the island nearest to where the strip
    /// is, never from one that has not come into view yet.
    pub fn take_over(&mut self) {
        let speed = |scene: &Self| {
            let strip = scene.strips.get(&scene.coast_now()?.lane)?;
            Some((scene.coast_now()?.lane, strip.cam.velocity))
        };
        let was = speed(self);
        self.stop_coasting();
        self.coast = None;
        if let Some((id, speed)) = was
            && let Some(strip) = self.strips.get_mut(&id)
        {
            strip.cam.velocity = speed;
        }
    }

    /// The fingers left at `raw`, `speed` fast. The swipe began at `from`.
    pub(crate) fn land_strip(&mut self, id: LaneId, from: f32, raw: f32, speed: f32) {
        let Some(layout) = self.layout_of(id) else {
            return;
        };
        let (Some(lane), Some(strip)) = (self.lanes.get(id), self.strips.get(&id)) else {
            return;
        };
        let speed = speed.clamp(-feel::FASTEST, feel::FASTEST);
        let (moved, end) = (raw - from, raw + speed * feel::CARRY);
        let (rest, focus) = (strip.cam.target, lane.focus.col);
        let thrown = speed.abs() > feel::FLICK;
        let far = moved.abs() > feel::MEANT;
        // Caught between two stops, it did not begin at one.
        let caught = (from - rest).abs() > 1.0;
        if !thrown && !far {
            match caught {
                true => self.let_strip_go(id),
                false => self.send_strip(id, focus, layout.cam_for(focus, rest), speed),
            }
            return;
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
        let (col, stop) = to.copied().unwrap_or((focus, layout.cam_for(focus, rest)));
        self.send_strip(id, col, stop, speed);
    }

    /// Off to `stop`, where column `col` has the focus, `speed` fast as it starts.
    fn send_strip(&mut self, id: LaneId, col: usize, stop: f32, speed: f32) {
        let way = match self.strips.get(&id) {
            Some(strip) if stop < strip.cam.value => -1.0,
            _ => 1.0,
        };
        self.coast_to(id, col, way);
        // As fast as the fingers were, however fast the panels are set to move.
        let pace = self.pace.max(0.01);
        if let Some(strip) = self.strips.get_mut(&id) {
            let cam = &mut strip.cam;
            let max = strip.layout.max_cam;
            // Past an end the strip gave way to the fingers less and less, and only comes back.
            let past = (cam.value < 0.0 && speed < 0.0) || (cam.value > max && speed > 0.0);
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

    /// The lane's focus goes to this column; the keyboard follows once the strip has settled.
    fn coast_to(&mut self, id: LaneId, col: usize, way: f32) {
        let keeps = self
            .keeps_focus()
            .or_else(|| self.lanes.get(id)?.focused())
            .map(|tile| tile.id);
        let Some(lane) = self.lanes.get_mut(id) else {
            return;
        };
        if lane.focus.col != col {
            lane.focus.col = col;
            lane.clamp_focus();
        }
        self.coast = keeps.map(|keeps| Coast {
            lane: id,
            keeps,
            to: lane.focus,
            way,
        });
    }
}

/// Where the strip rests when it shows column `index` coming from the other side.
fn toward(layout: &LaneLayout, index: usize, way: f32) -> f32 {
    layout.cam_for(index, if way > 0.0 { 0.0 } else { layout.max_cam })
}
