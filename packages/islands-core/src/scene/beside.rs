//! What opens from something in an island, as a page does from a link in a chat.

use super::*;
use crate::action::Action;

impl Scene {
    /// Puts `content` right of `by`, or of the island with the focus when that is not open. With
    /// `go` it gets the focus; without, the view and the focus stay on what they are on. One that is
    /// open already stays where it is.
    pub fn open_beside(&mut self, content: Content, by: Option<ContentId>, go: bool) {
        self.recall(|l| {
            let there = |id| l.place(id).is_some();
            there(content.id) || by.is_some_and(there)
        });
        if let Some(place) = self.lanes.place(content.id) {
            if go {
                self.leave_overview();
                self.act(Action::SelectTab(place.tile, place.tab));
            }
            return;
        }
        self.drag_cancel();
        // A held gap knows its two columns by their numbers, and a new one can come between them.
        self.resize_drop();
        self.finish_swipe();
        let by = by.and_then(|id| self.lanes.place(id));
        let lane = by.map(|place| place.lane);
        let Some(lane) = lane.or_else(|| self.lanes.current().map(|lane| lane.id)) else {
            let row = Row::new(self.lanes.fresh_id(), true);
            self.open(content, &row);
            return;
        };
        let stays = (!go).then(|| self.focus_from_edge(lane)).flatten();
        if let Some(lane) = self.lanes.get_mut(lane) {
            let by = by.and_then(|place| lane.find(place.tile));
            let at = (by.unwrap_or(lane.focus).col + 1).min(lane.columns.len());
            let column = Column::new(vec![Tile::new(&[content], 0, 1.0)], Width::Auto);
            lane.columns.insert(at, column);
            if go {
                lane.focus = Focus { col: at, tile: 0 };
            } else if at <= lane.focus.col {
                lane.focus.col += 1;
            }
        }
        if go {
            self.unblur();
            self.leave_overview();
            let at = self.lanes.index(lane).unwrap_or_default();
            self.go_lane(at as i32);
        }
        self.relayout(true);
        // One that opened left of the focus pushed it along, so the strip goes along too.
        if let Some(from) = stays
            && let Some(now) = self.focus_from_edge(lane)
            && let (Some(strip), Some(col)) = (
                self.strips.get(&lane),
                self.lanes.get(lane).map(|lane| lane.focus.col),
            )
        {
            let cam = strip.layout.cam_for(col, strip.cam.target + now - from);
            self.scroll_to(lane, cam);
        }
    }

    /// How far right of the view's left edge the column with the focus of `lane` starts.
    fn focus_from_edge(&self, lane: LaneId) -> Option<f32> {
        let strip = self.strips.get(&lane)?;
        let x = strip.layout.column_x(self.lanes.get(lane)?.focus.col)?;
        Some(x - strip.cam.target)
    }

    /// Scrolls so that `content`, which has just opened from `by`, and `by` are both whole in view,
    /// when there is room for the two. Otherwise the strip stays where it went for `content`.
    pub fn show_with(&mut self, content: ContentId, by: ContentId) {
        let (Some(at), Some(by)) = (self.lanes.place(content), self.lanes.place(by)) else {
            return;
        };
        let Some(lane) = self.lanes.current().filter(|lane| lane.id == at.lane) else {
            return;
        };
        let (Some(at), Some(by)) = (lane.find(at.tile), lane.find(by.tile)) else {
            return;
        };
        let id = lane.id;
        let both = |strip: &LaneAnim| {
            let cam = strip.cam.target;
            strip.layout.cam_for_both(by.col, at.col, cam)
        };
        if let Some(cam) = self.strips.get(&id).and_then(both) {
            self.scroll_to(id, cam);
        }
    }

    /// Whether `content` can be seen where the strip comes to rest: its tab is in front, and all of
    /// it shows, or as much as the window has room for.
    pub fn in_view(&self, content: ContentId) -> bool {
        let Some(lane) = self.lanes.current() else {
            return false;
        };
        let front = |tile: &&Tile| tile.content().id == content;
        let Some(tile) = lane.tiles().find(front) else {
            return false;
        };
        let Some(strip) = self.strips.get(&lane.id) else {
            return false;
        };
        strip.layout.rect(tile.id).is_some_and(|rect| {
            let from = rect.x.max(strip.cam.target);
            let to = (rect.x + rect.w).min(strip.cam.target + self.view.w);
            to - from > rect.w.min(self.view.w) - 1.0
        })
    }

    fn scroll_to(&mut self, lane: LaneId, cam: f32) {
        let current = self.lanes.current().map(|lane| lane.id) == Some(lane);
        if let Some(strip) = self.strips.get_mut(&lane) {
            // A lane out of sight has no reason to be on its way.
            match current {
                true => strip.cam.to(cam),
                false => strip.cam.follow(cam),
            }
        }
        if let Some(lane) = self.lanes.get_mut(lane) {
            lane.scroll = cam;
        }
    }

    /// Puts `content` in a tab right behind the one of `by`, or beside it when that is in no island.
    /// `go` as in `open_beside`.
    pub fn open_tab_behind(&mut self, content: Content, by: ContentId, go: bool) {
        self.recall(|l| l.place(content.id).is_some() || l.place(by).is_some());
        let open = self.lanes.place(content.id).is_some();
        let Some(place) = self.lanes.place(by).filter(|_| !open) else {
            self.open_beside(content, Some(by), go);
            return;
        };
        self.drag_cancel();
        self.finish_swipe();
        if let Some(tile) = self.lanes.tile_mut(place.tile) {
            tile.push_behind(place.tab, content, go);
        }
        if go {
            self.unblur();
            self.leave_overview();
            self.focus_tile(place.tile);
        }
        self.relayout(true);
    }

    /// Adds `content` as a new active tab inside `tile`, leaving the island in place.
    pub fn open_tab_in(&mut self, tile: TileId, content: Content) {
        self.recall(|l| l.tile(tile).is_some() || l.place(content.id).is_some());
        if let Some(place) = self.lanes.place(content.id) {
            self.leave_overview();
            self.act(Action::SelectTab(place.tile, place.tab));
            return;
        }
        self.drag_cancel();
        self.finish_swipe();
        let Some(existing) = self.lanes.tile_mut(tile) else {
            self.open_beside(content, None, true);
            return;
        };
        existing.push(content);
        self.unblur();
        self.leave_overview();
        self.focus_tile(tile);
        self.relayout(true);
    }

    /// Puts `all` next to each other in their order, around the one of them that is `by` and is open
    /// already: as tabs of its island, or as islands left and right of it. Those open elsewhere move
    /// there. The focus stays on `by`.
    pub fn gather(&mut self, all: &[Content], by: ContentId, tabs: bool) {
        if self.lanes.place(by).is_none() {
            return;
        }
        for content in all.iter().filter(|content| content.id != by) {
            self.remove_content(content.id);
        }
        let Some(place) = self.lanes.place(by) else {
            return;
        };
        let others = all.iter().enumerate().filter(|(_, c)| c.id != by);
        if tabs {
            if let Some(tile) = self.lanes.tile_mut(place.tile) {
                others.for_each(|(i, content)| tile.insert(place.tab + i, *content));
            }
        } else if let Some(lane) = self.lanes.get_mut(place.lane)
            && let Some(at) = lane.find(place.tile)
        {
            for (i, content) in others {
                let column = Column::new(vec![Tile::new(&[*content], 0, 1.0)], Width::Auto);
                lane.columns.insert(at.col + i, column);
            }
            lane.focus = lane.find(place.tile).unwrap_or(at);
        }
        self.relayout(true);
    }
}
