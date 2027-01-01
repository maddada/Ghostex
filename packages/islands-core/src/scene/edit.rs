//! What each `Action` does, and what the app does to the lanes from outside.

use super::*;
use crate::action::Action;

impl Scene {
    /// Returns false when there was nothing to do.
    pub fn act(&mut self, action: Action) -> bool {
        use Action::*;
        if self.drag.is_some() {
            return false;
        }
        self.end_coast();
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
            CloseTab(id, tab) => {
                let tile = self.lanes.tile(id);
                let Some(at) = tile.and_then(|t| t.tabs.iter().position(|t| t.id == tab)) else {
                    return false;
                };
                self.close(id, Some(at))
            }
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
                if c.width == Width::Fill {
                    c.width = c.unfilled;
                } else {
                    c.unfilled = c.width;
                    c.width = Width::Fill;
                }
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
            LaneNext => self.walk_to_lane(self.lanes.at() as i32 + 1),
            LanePrev => self.walk_to_lane(self.lanes.at() as i32 - 1),
            Lane(i) => self.go_lane(i as i32),
            LaneById(id) => {
                self.recall(|l| l.id == id);
                let at = self.lanes.index(id);
                at.is_some_and(|at| self.go_lane(at as i32))
            }
            DropLane(id) => {
                if !self.lanes.all().any(|l| l.id == id && l.is_empty()) {
                    return false;
                }
                self.lanes.remove(id);
                self.relayout(true);
                true
            }
        }
    }

    pub(crate) fn leave_overview(&mut self) {
        self.pinching = false;
        self.overview.to(0.0);
    }

    /// To the lane beside this one, which the opposite step finds again (`Lanes::walked`). Returns
    /// whether it is another lane than before.
    pub(crate) fn walk_to_lane(&mut self, to: i32) -> bool {
        let from = self.lanes.current().map(|lane| lane.id);
        let went = self.go_lane(to);
        if let Some(from) = from.filter(|_| went) {
            self.lanes.walk_from(from);
        }
        went
    }

    /// Returns whether it is another lane than before.
    pub(crate) fn go_lane(&mut self, to: i32) -> bool {
        if to < 0 || to as usize >= self.lanes.list().len() {
            return false;
        }
        let (from, to) = (self.lanes.at(), to as usize);
        let changed = from != to;
        if changed {
            // The gap that is held belongs to the lane that goes out of view.
            self.resize_drop();
        }
        self.jump(from, to);
        self.lanes.go(to);
        self.lane_pos.to(to as f32);
        if changed && !self.in_overview() {
            self.arrive();
        }
        self.relayout(true);
        changed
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
        self.walk_to_lane(self.lanes.at() as i32 + dir)
    }

    /// Goes to it where it is open. Otherwise it opens in `row`: right of the island that has the
    /// focus there, or in a lane of its own.
    pub fn open(&mut self, content: Content, row: &Row) {
        self.drag_cancel();
        self.end_coast();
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
        }
        let at = self.lanes.index(id).unwrap_or_default();
        self.go_lane(at as i32);
        self.relayout(true);
    }

    /// Goes to it where it is open. Otherwise it takes the place of the first of `over` that is the
    /// tab in front of an island of `row`'s lane, and with none of them there it opens as in `open`.
    pub fn open_over(&mut self, content: Content, row: &Row, over: &[ContentId]) {
        // With another chat the user is somewhere else than where they walked to.
        if matches!(content.kind, ContentKind::Chat | ContentKind::Terminal) {
            self.lanes.end_walk();
        }
        self.recall(|l| l.id == row.lane || l.place(content.id).is_some());
        let front = |id: &ContentId| {
            let place = self.lanes.get(row.lane)?.place(*id)?;
            let tile = self.lanes.tile(place.0)?;
            (tile.active == place.1).then_some((*id, tile.id))
        };
        let open = self.lanes.place(content.id).is_some();
        let Some((old, tile)) = over.iter().find_map(front).filter(|_| !open) else {
            self.open(content, row);
            return;
        };
        self.drag_cancel();
        self.end_coast();
        self.finish_swipe();
        self.unblur();
        self.leave_overview();
        self.replace_content(old, content);
        self.focus_tile(tile);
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
            GLIDE,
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
            tile.remove(i);
            self.relayout(true);
            return true;
        }
        if self.lanes.current().is_some_and(|lane| lane.id == at) {
            // While the numbers of the columns beside the gap still fit.
            self.resize_drop();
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
        lane.keep_if_empty();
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

    /// The island with `content` stays as wide as it is, whatever takes its place there. With `kind`
    /// it is one that just opened, and as wide as one with that. When a column comes or goes the lane
    /// is laid out as usual again.
    ///
    /// CDXC:Islands 2026-12-29 DECISION:
    /// User: "when I click on New Chat in the empty pane, it animates very weirdly. Please fix it". The empty pane turns into the chat where it is, at its size, and nothing beside it moves. An empty pane gets more of the view than a chat, so without this the panes changed their widths when the chat was there.
    pub fn as_wide_as(&mut self, content: ContentId, kind: Option<ContentKind>) {
        let Some(place) = self.lanes.place(content) else {
            return;
        };
        let Some(lane) = self.lanes.get_mut(place.lane) else {
            return;
        };
        let (at, columns) = (lane.find(place.tile), lane.columns.len());
        let Some(column) = at.and_then(|at| lane.columns.get_mut(at.col)) else {
            return;
        };
        let weights = column.tiles.iter().map(|tile| {
            let like = kind.filter(|_| tile.id == place.tile);
            weight(like.unwrap_or(tile.content().kind))
        });
        let now = weights.fold(1.0, f32::max);
        column.held.get_or_insert((now, columns));
        self.relayout(true);
    }

    /// Drops empty columns and lanes with nothing open, and keeps each lane's focus where it was.
    ///
    /// CDXC:Islands 2026-12-23 WHY: every project is a lane, about 40 of them, so a window has only those something is open in and the sidebar has all. Since 2026-12-28 also those the user emptied (`Lane::kept`).
    pub(crate) fn tidy(&mut self) {
        for lane in self.lanes.list_mut() {
            let focused = lane.columns.get(lane.focus.col).map(|c| c.id);
            lane.columns.retain(|c| !c.tiles.is_empty());
            if let Some(col) = focused.and_then(|id| lane.columns.iter().position(|c| c.id == id)) {
                lane.focus.col = col;
            }
            lane.clamp_focus();
        }
        let gone = |l: &&Lane| l.is_over();
        while let Some(id) = self.lanes.list().iter().find(gone).map(|l| l.id) {
            self.lanes.remove(id);
        }
    }
}
