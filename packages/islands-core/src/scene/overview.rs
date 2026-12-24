//! The overview: zoomed out, every lane the user made has a row of its own, then comes the button
//! for one more, then the ungrouped chats, as many beside each other as fit.

use super::*;

/// The range lanes are shrunk to. When they do not all fit at the least, the list scrolls with the
/// lane in view.
const LEAST: f32 = 0.12;
const MOST: f32 = 0.6;
/// Between the button for one more lane and the word over the ungrouped chats.
const UNGROUPED_GAP: f32 = 14.0;
/// Room for that button's words in any language.
const NEW_LANE_W: f32 = 240.0;

/// Maps a lane's strip (`LaneLayout`) to the stage.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LaneMap {
    pub(crate) origin: Point,
    pub(crate) scale: f32,
}

impl LaneMap {
    pub(crate) fn rect(&self, r: Rect) -> Rect {
        Rect::new(
            self.origin.x + r.x * self.scale,
            self.origin.y + r.y * self.scale,
            r.w * self.scale,
            r.h * self.scale,
        )
    }

    pub(crate) fn local(&self, p: Point) -> Point {
        pt(
            (p.x - self.origin.x) / self.scale,
            (p.y - self.origin.y) / self.scale,
        )
    }
}

/// Where everything rests when zoomed out.
struct Far {
    scale: f32,
    /// Where each lane's strip starts, in their order.
    lanes: Vec<Point>,
    new_lane: Point,
}

impl Scene {
    /// How zoomed out it is, for looks: never past either end.
    pub(crate) fn zoomed(&self) -> f32 {
        self.overview.value.clamp(0.0, 1.0)
    }

    pub(crate) fn lane_map(&self, lane: LaneId) -> LaneMap {
        let view = self.view;
        let Some(strip) = self.strips.get(&lane) else {
            return LaneMap {
                origin: pt(view.x, view.y),
                scale: 1.0,
            };
        };
        let rank = match &self.jump {
            Some(jump) if jump.from == lane => jump.beside as f32,
            _ => strip.rank.value,
        };
        let down = rank - self.lane_pos.value;
        let near = pt(
            view.x - strip.cam.value,
            view.y + down * (view.h + LANE_GAP),
        );
        let z = self.overview.value.clamp(-0.08, 1.05);
        if z == 0.0 {
            return LaneMap {
                origin: near,
                scale: 1.0,
            };
        }
        let far = pt(strip.far.0.value, strip.far.1.value);
        LaneMap {
            origin: pt(lerp(near.x, far.x, z), lerp(near.y, far.y, z)),
            scale: lerp(1.0, self.far_scale.value, z),
        }
    }

    /// The lane that would stand where the one a jump started from does.
    pub(crate) fn left_out(&self, rank: usize, lane: LaneId) -> bool {
        self.overview.value == 0.0
            && self
                .jump
                .as_ref()
                .is_some_and(|jump| jump.beside == rank && jump.from != lane)
    }

    /// Before the view goes from the lane at `from` to the one at `to`.
    pub(crate) fn jump(&mut self, from: usize, to: usize) {
        if from.abs_diff(to) < 2 || self.overview.value != 0.0 || self.in_overview() {
            return;
        }
        let Some(lane) = self.lanes.list().get(from) else {
            return;
        };
        let beside = if to > from { to - 1 } else { to + 1 };
        let off = (self.lane_pos.value - self.lane_pos.target).clamp(-0.5, 0.5);
        self.jump = Some(Jump {
            from: lane.id,
            beside,
        });
        self.lane_pos.value = beside as f32 + off;
    }

    /// The button for one more lane.
    pub(crate) fn new_lane_button(&self) -> Rect {
        // Under the last lane all the way out, as if it were part of it.
        let last = self.lanes.made().checked_sub(1);
        let last = last.map(|last| self.lanes.list()[last].id);
        let ahead = last.and_then(|lane| {
            let (far, now) = (&self.strips.get(&lane)?.far, self.lane_map(lane));
            let far_bottom = far.1.value + self.view.h * self.far_scale.value;
            let bottom = now.origin.y + self.view.h * now.scale;
            Some(pt(now.origin.x - far.0.value, bottom - far_bottom))
        });
        let ahead = ahead.unwrap_or_default();
        // Always in reach, also when the list goes on past the window.
        let below = (1.0 - self.zoomed()) * self.view.h;
        let (first, last) = (self.view.y + 6.0, self.view.bottom() - NEW_LANE_H - 6.0);
        let y = (self.far_new.1.value + ahead.y)
            .min(last + below)
            .max(first);
        Rect::new(self.far_new.0.value + ahead.x, y, NEW_LANE_W, NEW_LANE_H)
    }

    fn zoomed_out(&self) -> Far {
        let view = self.view;
        let room = Size {
            w: view.w - OVERVIEW_PAD * 2.0,
            h: view.h - OVERVIEW_PAD * 2.0,
        };
        let made = self.lanes.made();
        let widest = self.lanes.list()[..made]
            .iter()
            .filter_map(|l| self.layout_of(l.id))
            .map(|l| l.spread_total())
            .fold(1.0, f32::max);
        // One chat fills the view; with pages beside it, it takes as much as they do.
        let loose = self.lanes.list()[made..]
            .iter()
            .map(|l| self.layout_of(l.id).map_or(view.w, |l| l.spread_total()))
            .collect::<Vec<_>>();
        // Where each starts, and in which row, with as many beside each other as fit.
        let places = |scale: f32| {
            let (mut row, mut x) = (0, 0.0);
            let mut places = Vec::with_capacity(loose.len());
            for wide in &loose {
                let wide = wide * scale;
                if x > 0.0 && x + wide > room.w + 0.5 {
                    (row, x) = (row + 1, 0.0);
                }
                places.push((row, x));
                x += wide + OVERVIEW_CELL_GAP;
            }
            places
        };
        let rows = |places: &[(usize, f32)]| places.last().map_or(0, |last| last.0 + 1);

        // Everything between the lanes, which stays its size.
        let fixed = |rows: usize| {
            let ungrouped = if rows > 0 {
                UNGROUPED_GAP + OVERVIEW_LABEL + (rows - 1) as f32 * OVERVIEW_ROW
            } else {
                0.0
            };
            made as f32 * (OVERVIEW_LABEL + OVERVIEW_ROW) + NEW_LANE_H + ungrouped
        };
        let widest_of_all = loose.iter().copied().fold(widest, f32::max);
        let fits = |scale: f32| {
            let rows = rows(&places(scale));
            widest_of_all * scale <= room.w + 0.5
                && fixed(rows) + (made + rows) as f32 * view.h * scale <= room.h + 0.5
        };
        let mut scale = MOST;
        if !fits(MOST) {
            let mut most = MOST;
            scale = LEAST;
            while most - scale > 0.0001 {
                let half = (scale + most) * 0.5;
                if fits(half) {
                    scale = half;
                } else {
                    most = half;
                }
            }
        }

        let h = view.h * scale;
        let places = places(scale);
        let rows = rows(&places);
        let ends = places.iter().zip(&loose).map(|(at, w)| at.1 + w * scale);
        let ungrouped = ends.fold(0.0, f32::max);
        let wide = if made > 0 { widest * scale } else { 0.0 };
        let wide = wide.max(ungrouped).max(NEW_LANE_W * 0.5);
        let left = view.x + ((view.w - wide) * 0.5).max(OVERVIEW_PAD);
        let mut lanes = Vec::with_capacity(made + loose.len());
        let mut y = 0.0;
        for _ in 0..made {
            lanes.push(pt(left, y + OVERVIEW_LABEL));
            y += OVERVIEW_LABEL + h + OVERVIEW_ROW;
        }
        let mut new_lane = pt(left, y);
        y += NEW_LANE_H + UNGROUPED_GAP + OVERVIEW_LABEL;
        for (row, x) in &places {
            lanes.push(pt(left + x, y + *row as f32 * (h + OVERVIEW_ROW)));
        }

        let all = fixed(rows) + (made + rows) as f32 * h;
        let top = if all <= room.h + 1.0 {
            (view.h - all) * 0.5
        } else {
            let at = lanes.get(self.lanes.at()).map_or(0.0, |p| p.y + h * 0.5);
            OVERVIEW_PAD - (at - room.h * 0.5).clamp(0.0, all - room.h)
        };
        new_lane.y += view.y + top;
        lanes.iter_mut().for_each(|p| p.y += view.y + top);
        Far {
            scale,
            lanes,
            new_lane,
        }
    }

    pub(super) fn lay_out_overview(&mut self, how: Motion) {
        let far = self.zoomed_out();
        let hidden = self.overview.value == 0.0;
        let go = |s: &mut Spring, to: f32| {
            let anew = matches!(how, Motion::Window(by) if (to - s.target).abs() > by + 24.0);
            if hidden || s.target.is_nan() {
                s.snap(to);
            } else if how == Motion::Glide || anew {
                s.to(to);
            } else {
                s.follow(to);
            }
        };
        if hidden || how == Motion::Glide {
            go(&mut self.far_scale, far.scale);
        } else {
            self.far_scale.follow(far.scale);
        }
        go(&mut self.far_new.0, far.new_lane.x);
        go(&mut self.far_new.1, far.new_lane.y);
        for (lane, at) in self.lanes.list().iter().zip(far.lanes) {
            if let Some(strip) = self.strips.get_mut(&lane.id) {
                go(&mut strip.far.0, at.x);
                go(&mut strip.far.1, at.y);
            }
        }
    }

    /// From one row of the overview to the next. Returns whether there is one.
    pub(crate) fn step_row(&mut self, dir: i32) -> bool {
        let (at, made) = (self.lanes.at() as i32, self.lanes.made() as i32);
        let last = self.lanes.list().len() as i32 - 1;
        if at < made {
            return self.go_lane(at + dir);
        }
        let spot = |lane: usize| {
            let far = &self.strips.get(&self.lanes.list().get(lane)?.id)?.far;
            Some((far.0.target, far.1.target))
        };
        let Some(from) = spot(at as usize) else {
            return false;
        };
        let away = |y: f32| (y - from.1) * dir as f32;
        // The next row, and in it what is nearest across.
        let next = (made..=last)
            .filter_map(|lane| Some((lane, spot(lane as usize)?)))
            .filter(|(_, (_, y))| away(*y) > 1.0)
            .min_by(|(_, a), (_, b)| {
                let across = |x: f32| (x - from.0).abs();
                let rows = (away(a.1) - away(b.1)).abs() > 1.0;
                match rows {
                    true => away(a.1).total_cmp(&away(b.1)),
                    false => across(a.0).total_cmp(&across(b.0)),
                }
            });
        match next {
            Some((lane, _)) => self.go_lane(lane),
            None => dir < 0 && self.go_lane(made - 1),
        }
    }

    /// From one ungrouped chat of the overview to the one beside it.
    pub(crate) fn step_cell(&mut self, dir: i32) -> bool {
        let to = self.lanes.at() as i32 + dir;
        to >= self.lanes.made() as i32 && self.go_lane(to)
    }
}
