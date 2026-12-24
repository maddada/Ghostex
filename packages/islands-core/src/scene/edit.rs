//! What each `Action` does, and what the app does to the lanes from outside.

use super::*;
use crate::action::Action;

/// Where `Scene::move_to` puts something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// One of the user's, right of the island that has the focus there. It may have nothing open
    /// yet.
    Lane(LaneId),
    NewLane,
    /// Out of its lane: each of its chats is one of its own from then on.
    Ungrouped,
}

impl Scene {
    /// Returns false when there was nothing to do.
    pub fn act(&mut self, action: Action) -> bool {
        use Action::*;
        if self.drag.is_some() {
            return false;
        }
        if !matches!(action, ToggleOverview) {
            self.unblur();
        }
        match action {
            FocusLeft => self.focus_h(-1),
            FocusRight => self.focus_h(1),
            FocusUp => self.focus_v(-1),
            FocusDown => self.focus_v(1),
            MoveLeft => self.move_h(-1),
            MoveRight => self.move_h(1),
            MoveUp => self.move_v(-1),
            MoveDown => self.move_v(1),
            Merge => self.merge(),
            NextTab => self.step_tab(1),
            PrevTab => self.step_tab(-1),
            SelectTab(id, i) => {
                if let Some(t) = self.lanes.tile_mut(id) {
                    t.active = i.min(t.tabs.len() - 1);
                }
                self.focus_tile(id)
            }
            CloseTab(id, i) => self.close(id, Some(i)),
            Close => {
                let Some(t) = self.lanes.current().and_then(|l| l.focused()) else {
                    return false;
                };
                let (id, active) = (t.id, t.active);
                self.close(id, Some(active))
            }
            CloseTile(id) => self.close(id, None),
            ToggleFill => {
                // Alone in its lane it has all of the view already.
                let lane = self.lanes.current_mut().filter(|l| l.columns.len() > 1);
                let Some(c) = lane.and_then(|l| l.columns.get_mut(l.focus.col)) else {
                    return false;
                };
                c.width = if c.width == Width::Fill {
                    Width::Auto
                } else {
                    Width::Fill
                };
                self.leave_overview();
                self.relayout(true);
                true
            }
            FocusTile(id) => {
                self.leave_overview();
                self.focus_tile(id)
            }
            ToggleOverview => {
                let to = if self.in_overview() { 0.0 } else { 1.0 };
                self.pinching = false;
                self.overview.to(to);
                self.relayout(true);
                true
            }
            LaneNext => self.go_lane(self.lanes.at() as i32 + 1),
            LanePrev => self.go_lane(self.lanes.at() as i32 - 1),
            Lane(i) => self.go_lane(i as i32),
            LaneById(id) => {
                self.recall(|l| l.id == id);
                let at = self.lanes.index(id);
                at.is_some_and(|at| self.go_lane(at as i32))
            }
        }
    }

    pub(crate) fn leave_overview(&mut self) {
        self.pinching = false;
        self.overview.to(0.0);
    }

    /// Returns whether it is another lane than before.
    pub(crate) fn go_lane(&mut self, to: i32) -> bool {
        if to < 0 || to as usize >= self.lanes.list().len() {
            return false;
        }
        let (from, to) = (self.lanes.at(), to as usize);
        let changed = from != to;
        self.jump(from, to);
        self.lanes.go(to);
        self.lane_pos.to(to as f32);
        if changed && !self.in_overview() {
            self.arrive();
        }
        self.relayout(true);
        changed
    }

    /// One more lane for the overview, under the user's others, which comes into view. It has
    /// nothing in it and is gone again once the overview is left.
    pub fn new_lane(&mut self) -> LaneId {
        let mut lane = Lane::new(self.lanes.fresh_id());
        lane.waits = true;
        let id = lane.id;
        self.unfocused = false;
        self.add_lane(lane);
        self.relayout(true);
        let at = self.lanes.index(id).unwrap_or_default();
        self.go_lane(at as i32);
        id
    }

    /// Takes lanes out that wait for something to open in them.
    pub fn drop_waiting(&mut self, which: impl Fn(LaneId) -> bool) -> bool {
        let waits = |l: &Lane| l.waits && which(l.id);
        if self.drag.is_some() || !self.lanes.list().iter().any(waits) {
            return false;
        }
        for lane in self.lanes.list_mut().iter_mut().filter(|l| waits(l)) {
            lane.waits = false;
        }
        self.finish_swipe();
        self.tidy();
        self.relayout(true);
        true
    }

    /// Whether it can get a lane of its own outside the user's lanes: not what has one already.
    pub fn can_ungroup(&self, source: DragSource) -> bool {
        let (DragSource::Tile(id) | DragSource::Tab(id, _)) = source;
        self.lanes.lane_of(id).is_some_and(|lane| {
            let tabs = lane.tile(id).map_or(0, |tile| tile.tabs.len());
            let all = matches!(source, DragSource::Tile(_)) || tabs == 1;
            !lane.ungrouped || !all || lane.tiles().count() > 1
        })
    }

    /// Puts an island, or one of its tabs, somewhere else. The view stays where it is, or goes
    /// along when that was all there was in it.
    pub fn move_to(&mut self, source: DragSource, to: Destination) -> bool {
        let (DragSource::Tile(id) | DragSource::Tab(id, _)) = source;
        let Some(from) = self.lanes.lane_of(id) else {
            return false;
        };
        let possible = match to {
            Destination::Lane(to) => {
                from.id != to && self.lanes.get(to).is_none_or(|l| !l.ungrouped)
            }
            Destination::NewLane => true,
            Destination::Ungrouped => self.can_ungroup(source),
        };
        if self.drag.is_some() || !possible {
            return false;
        }
        let from = from.id;
        let in_view = self.lanes.current().is_some_and(|l| l.id == from);
        if let Destination::Lane(to) = to {
            self.recall(|l| l.id == to);
        }
        // In the overview it flies over; otherwise it goes out of sight and fades where it was.
        let over = self.in_overview();
        let frame = self.frame();
        let seen = frame.islands.iter().find(|i| i.tile == id).map(|i| i.rect);
        if !over && matches!(source, DragSource::Tile(_)) {
            self.fade_out(id);
        }
        let Some(new) = self.put(source, to, seen.filter(|_| over)) else {
            return false;
        };
        if in_view && self.lanes.get(from).is_none() {
            self.focus_tile(new);
        }
        self.relayout(true);
        true
    }

    /// Takes something out of its lane and puts it there. Returns the island it is in now, the
    /// first one when it is several. `seen` is where on the stage its way starts.
    pub(crate) fn put(
        &mut self,
        source: DragSource,
        to: Destination,
        seen: Option<Rect>,
    ) -> Option<TileId> {
        self.note_left(&self.contents_of(source));
        let (tile, _) = self.take(source)?;
        let new = match to {
            Destination::Ungrouped => {
                let mut tabs = tile.tabs;
                // The one that showed comes first.
                tabs.rotate_left(tile.active);
                let mut first = None;
                for tab in tabs {
                    self.moved.push(tab.content.id);
                    let lane = Lane::ungrouped(self.lanes.fresh_id(), tab.content);
                    first = first.or(lane.focused().map(|t| (lane.id, t.id)));
                    self.add_lane(lane);
                }
                first
            }
            Destination::Lane(_) | Destination::NewLane => {
                let to = match to {
                    Destination::Lane(to) => to,
                    _ => self.lanes.fresh_id(),
                };
                if self.lanes.get(to).is_none() {
                    self.add_lane(Lane::new(to));
                }
                let id = tile.id;
                self.moved.extend(tile.tabs.iter().map(|t| t.content.id));
                self.tiles.remove(&id);
                let lane = self.lanes.get_mut(to)?;
                let at = if lane.columns.is_empty() {
                    0
                } else {
                    lane.focus.col + 1
                };
                let tile = Tile { share: 1.0, ..tile };
                lane.columns
                    .insert(at, Column::new(vec![tile], Width::Auto));
                lane.focus = Focus { col: at, tile: 0 };
                Some((to, id))
            }
        };
        self.tidy();
        self.relayout(true);
        let (lane, id) = new?;
        if let Some(seen) = seen {
            self.grow_from(id, lane, seen);
            self.relayout(true);
        }
        Some(id)
    }

    pub(crate) fn contents_of(&self, source: DragSource) -> Vec<ContentId> {
        let (DragSource::Tile(id) | DragSource::Tab(id, _)) = source;
        let tabs = self.lanes.tile(id).map_or(&[][..], |t| &t.tabs);
        let tabs = match source {
            DragSource::Tile(_) => tabs,
            DragSource::Tab(_, tab) => tabs.get(tab..=tab).unwrap_or_default(),
        };
        tabs.iter().map(|t| t.content.id).collect()
    }

    /// Goes to an island in any lane, without leaving the overview.
    pub(crate) fn focus_tile(&mut self, id: TileId) -> bool {
        let Some(at) = self.lanes.lane_of(id).and_then(|l| self.lanes.index(l.id)) else {
            return false;
        };
        self.unfocused = false;
        self.go_lane(at as i32);
        if let Some(lane) = self.lanes.current_mut()
            && let Some(focus) = lane.find(id)
        {
            lane.focus = focus;
        }
        self.relayout(true);
        true
    }

    pub(crate) fn focus_h(&mut self, dir: i32) -> bool {
        let over = self.in_overview();
        let Some(lane) = self.lanes.current_mut() else {
            return false;
        };
        let to = lane.focus.col as i32 + dir;
        if to < 0 || to as usize >= lane.columns.len() {
            return over && lane.ungrouped && self.step_cell(dir);
        }
        lane.focus.col = to as usize;
        lane.clamp_focus();
        self.relayout(true);
        true
    }

    fn focus_v(&mut self, dir: i32) -> bool {
        let Some(lane) = self.lanes.current_mut() else {
            return false;
        };
        let focus = lane.focus;
        let tiles = lane.columns.get(focus.col).map_or(0, |c| c.tiles.len());
        let to = focus.tile as i32 + dir;
        if to >= 0 && (to as usize) < tiles {
            lane.focus.tile = to as usize;
            self.relayout(true);
            return true;
        }
        if self.in_overview() {
            return self.step_row(dir);
        }
        self.go_lane(self.lanes.at() as i32 + dir)
    }

    /// Goes to it where it is open. Otherwise it opens in `row`: right of the island that has the
    /// focus there, or in a lane of its own.
    pub fn open(&mut self, content: Content, row: &Row) {
        self.drag_cancel();
        self.unblur();
        self.leave_overview();
        self.recall(|l| l.id == row.lane || l.place(content.id).is_some());
        if let Some(place) = self.lanes.place(content.id) {
            self.act(Action::SelectTab(place.tile, place.tab));
            return;
        }
        self.finish_swipe();
        let id = row.lane;
        if self.lanes.get(id).is_none() {
            self.add_lane(row.empty());
            self.relayout(true);
        }
        if let Some(lane) = self.lanes.get_mut(id) {
            let at = (lane.focus.col + 1).min(lane.columns.len());
            let tile = Tile::new(&[content], 0, 1.0);
            lane.columns
                .insert(at, Column::new(vec![tile], Width::Auto));
            lane.focus = Focus { col: at, tile: 0 };
            lane.waits = false;
        }
        let at = self.lanes.index(id).unwrap_or_default();
        self.go_lane(at as i32);
        self.relayout(true);
    }

    fn step_tab(&mut self, dir: i32) -> bool {
        let lane = self.lanes.current_mut();
        let Some(tile) = lane.and_then(|l| l.tile_mut(l.focused()?.id)) else {
            return false;
        };
        let n = tile.tabs.len() as i32;
        tile.active = (tile.active as i32 + dir).rem_euclid(n) as usize;
        self.relayout(true);
        n > 1
    }

    fn move_h(&mut self, dir: i32) -> bool {
        let Some(lane) = self.lanes.current() else {
            return false;
        };
        let focus = lane.focus;
        let Some(tile) = lane.focused() else {
            return false;
        };
        let (id, active) = (tile.id, tile.active);
        let (tabs, stacked) = (tile.tabs.len() > 1, lane.columns[focus.col].tiles.len() > 1);
        if tabs || stacked {
            // Out into a column of its own, starting from where it is.
            let from = self.tiles.get(&id).map(|a| a.rect());
            let taken = self.take(if tabs {
                DragSource::Tab(id, active)
            } else {
                DragSource::Tile(id)
            });
            let Some((tile, _)) = taken else { return false };
            let new = tile.id;
            let column = Column::new(vec![Tile { share: 1.0, ..tile }], Width::Auto);
            let at = if dir > 0 { focus.col + 1 } else { focus.col };
            if let Some(lane) = self.lanes.current_mut() {
                lane.columns.insert(at, column);
                lane.focus = Focus { col: at, tile: 0 };
            }
            if let Some(r) = from.filter(|_| !self.tiles.contains_key(&new)) {
                let mut a = TileAnim::at(r.inset(12.0), 0.0);
                a.opacity.to(1.0);
                self.tiles.insert(new, a);
            }
            self.relayout(true);
            return true;
        }
        let to = focus.col as i32 + dir;
        if to < 0 || to as usize >= lane.columns.len() {
            return false;
        }
        if let Some(lane) = self.lanes.current_mut() {
            lane.columns.swap(focus.col, to as usize);
            lane.focus.col = to as usize;
        }
        self.relayout(true);
        true
    }

    fn move_v(&mut self, dir: i32) -> bool {
        let Some(lane) = self.lanes.current_mut() else {
            return false;
        };
        let focus = lane.focus;
        let tiles = lane.columns.get(focus.col).map_or(0, |c| c.tiles.len());
        if tiles > 1 {
            let to = focus.tile as i32 + dir;
            if to < 0 || to as usize >= tiles {
                return false;
            }
            lane.columns[focus.col].tiles.swap(focus.tile, to as usize);
            lane.focus.tile = to as usize;
        } else {
            // Alone in its column: under (or over) its left neighbour.
            if lane.columns.len() < 2 {
                return false;
            }
            let into = if focus.col > 0 { focus.col - 1 } else { 1 };
            let tile = lane.columns[focus.col].tiles.remove(0);
            let tile = Tile { share: 1.0, ..tile };
            let host = &mut lane.columns[into].tiles;
            host.iter_mut().for_each(|t| t.share = 1.0);
            let at = if dir > 0 { host.len() } else { 0 };
            host.insert(at, tile);
            lane.columns.remove(focus.col);
            let col = if into > focus.col { into - 1 } else { into };
            lane.focus = Focus { col, tile: at };
        }
        self.relayout(true);
        true
    }

    fn merge(&mut self) -> bool {
        let Some(lane) = self.lanes.current() else {
            return false;
        };
        let f = lane.focus;
        let Some(tile) = lane.focused() else {
            return false;
        };
        let id = tile.id;
        let columns = &lane.columns;
        let into = if f.tile > 0 {
            columns[f.col].tiles[f.tile - 1].id
        } else if f.col > 0 {
            columns[f.col - 1].tiles[0].id
        } else if let Some(c) = columns.get(1) {
            c.tiles[0].id
        } else {
            return false;
        };
        self.fade_out(id);
        if let Some(lane) = self.lanes.current_mut() {
            let tile = lane.columns[f.col].tiles.remove(f.tile);
            if let Some(t) = lane.tile_mut(into) {
                t.active = t.tabs.len() + tile.active;
                t.tabs.extend(tile.tabs);
            }
        }
        self.tidy();
        self.focus_tile(into)
    }

    /// Leaves a copy of an island behind that fades away where it stood.
    pub(crate) fn fade_out(&mut self, id: TileId) {
        let Some(lane) = self.lanes.lane_of(id) else {
            return;
        };
        let (Some(tile), Some(a)) = (lane.tile(id), self.tiles.get(&id)) else {
            return;
        };
        let (lane, tile) = (lane.id, tile.clone());
        let r = a.rect();
        let mut anim = TileAnim::at(r, a.opacity.value);
        anim.focus.snap(a.focus.value);
        anim.nth.snap(a.nth.value);
        anim.above.snap(a.above.value);
        anim.cut.snap(a.cut.value);
        anim.held = a.held;
        anim.go(
            Rect::new(r.x + r.w * 0.03, r.y + r.h * 0.03, r.w * 0.94, r.h * 0.94),
            Motion::Glide,
        );
        anim.opacity.to(0.0);
        let map = self.lane_map(lane);
        self.closing.push(Closing {
            lane,
            map,
            tile,
            anim,
        });
    }

    /// Closes a tab, or the whole island without one (or with its last one), in any lane. The
    /// lane's focus goes to the island on the left, where the closed one usually came from, but
    /// only when it was the closed island's.
    fn close(&mut self, id: TileId, tab: Option<usize>) -> bool {
        let Some(at) = self.lanes.lane_of(id).map(|l| l.id) else {
            return false;
        };
        let Some(tile) = self.lanes.tile_mut(id) else {
            return false;
        };
        if let Some(i) = tab.filter(|_| tile.tabs.len() > 1) {
            tile.tabs.remove(i.min(tile.tabs.len() - 1));
            if tile.active > i || tile.active >= tile.tabs.len() {
                tile.active = tile.active.saturating_sub(1);
            }
            self.relayout(true);
            return true;
        }
        self.fade_out(id);
        let Some(lane) = self.lanes.get_mut(at) else {
            return false;
        };
        let focused = lane.focused().map(|t| t.id);
        let Some(f) = lane.find(id) else {
            return false;
        };
        lane.columns[f.col].tiles.remove(f.tile);
        if lane.columns[f.col].tiles.is_empty() && focused == Some(id) {
            lane.columns.remove(f.col);
            lane.focus = Focus {
                col: f.col.saturating_sub(1),
                tile: 0,
            };
        }
        self.tidy();
        if let Some(lane) = self.lanes.get_mut(at)
            && let Some(f) = focused.and_then(|id| lane.find(id))
        {
            lane.focus = f;
        }
        self.relayout(true);
        true
    }

    /// Takes something out of its lane that no longer exists.
    pub fn remove_content(&mut self, content: ContentId) -> bool {
        let Some(place) = self.lanes.place(content) else {
            return self.lanes.change_aside(content, None);
        };
        self.drag_cancel();
        self.close(place.tile, Some(place.tab))
    }

    /// The same tab shows something else from now on (a new chat got its real session).
    pub fn replace_content(&mut self, old: ContentId, new: Content) -> bool {
        let Some(place) = self.lanes.place(old) else {
            return self.lanes.change_aside(old, Some(new));
        };
        if let Some(t) = self.lanes.tile_mut(place.tile) {
            t.tabs[place.tab].content = new;
        }
        true
    }

    /// Drops empty columns and lanes with nothing open, and keeps each lane's focus where it was.
    ///
    /// CDXC:Islands 2026-12-23 WHY: every project is a lane, about 40 of them, so a window has only those something is open in and the sidebar has all.
    pub(crate) fn tidy(&mut self) {
        for lane in self.lanes.list_mut() {
            let focused = lane.columns.get(lane.focus.col).map(|c| c.id);
            lane.columns.retain(|c| !c.tiles.is_empty());
            if let Some(col) = focused.and_then(|id| lane.columns.iter().position(|c| c.id == id)) {
                lane.focus.col = col;
            }
            lane.clamp_focus();
            lane.waits &= lane.is_empty();
        }
        let gone = |l: &&Lane| l.is_empty() && !l.waits;
        while let Some(id) = self.lanes.list().iter().find(gone).map(|l| l.id) {
            self.lanes.remove(id);
        }
    }
}
