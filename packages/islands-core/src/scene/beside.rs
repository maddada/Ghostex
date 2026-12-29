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
        self.finish_swipe();
        let by = by.and_then(|id| self.lanes.place(id));
        let lane = by.map(|place| place.lane);
        let Some(lane) = lane.or_else(|| self.lanes.current().map(|lane| lane.id)) else {
            let row = Row::new(self.lanes.fresh_id(), true);
            self.open(content, &row);
            return;
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: u64) -> Content {
        Content {
            id: ContentId(id),
            kind: ContentKind::Chat,
        }
    }

    fn view(id: u64) -> Content {
        Content {
            id: ContentId(id),
            kind: ContentKind::View,
        }
    }

    /// A lane whose gap between columns 0 and 1 is being dragged, the strip scrolled to `cam`
    /// while the focus sits on column 0.
    fn gap_dragged(moved: bool) -> Scene {
        let mut lane = Lane::new(LaneId(1));
        lane.columns = vec![
            Column::new(vec![Tile::new(&[chat(1)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[chat(2)], 0, 1.0)], Width::Auto),
            Column::new(vec![Tile::new(&[chat(3)], 0, 1.0)], Width::Auto),
        ];
        lane.focus = Focus { col: 0, tile: 0 };
        let mut scene = Scene::new(Lanes::new(vec![lane], Some(LaneId(1)), 1));
        scene.set_area(
            Size { w: 600.0, h: 400.0 },
            Rect::new(0.0, 0.0, 600.0, 400.0),
        );
        scene.resize = Some(Resize::Columns {
            left: 0,
            right: 1,
            x: 0.0,
            a: 100.0,
            b: 100.0,
            room: 200.0,
            fits: true,
            home: 0.0,
            cam: 123.0,
        });
        scene.resized = moved;
        scene
    }

    fn scroll(scene: &Scene) -> f32 {
        scene.lanes.get(LaneId(1)).unwrap().scroll
    }

    #[test]
    fn open_beside_ends_a_column_gap_drag() {
        let mut scene = gap_dragged(true);

        scene.open_beside(view(10), Some(ContentId(3)), false);

        assert!(!scene.resizing());
        assert!(scene.lanes.place(ContentId(10)).is_some());
        assert_eq!(scroll(&scene), 0.0);
        assert_eq!(
            scene.focused().map(|tile| tile.content().id),
            Some(ContentId(1))
        );
    }

    #[test]
    fn open_tab_behind_ends_a_column_gap_drag() {
        let mut scene = gap_dragged(true);

        scene.open_tab_behind(view(10), ContentId(1), false);

        assert!(!scene.resizing());
        assert!(scene.lanes.place(ContentId(10)).is_some());
        assert_eq!(scroll(&scene), 0.0);
    }

    #[test]
    fn open_tab_in_ends_a_column_gap_drag() {
        let mut scene = gap_dragged(true);
        let tile = scene.lanes.get(LaneId(1)).unwrap().columns[0].tiles[0].id;

        scene.open_tab_in(tile, view(10));

        assert!(!scene.resizing());
        assert!(scene.lanes.place(ContentId(10)).is_some());
        assert_eq!(scroll(&scene), 0.0);
    }

    #[test]
    fn bring_back_ends_a_column_gap_drag() {
        let mut scene = gap_dragged(true);
        let was = scene.was(ContentId(3)).unwrap();
        scene.remove_content(ContentId(3));

        scene.bring_back(chat(3), &was, false);

        assert!(!scene.resizing());
        assert!(scene.lanes.place(ContentId(3)).is_some());
        assert_eq!(scroll(&scene), 0.0);
    }

    #[test]
    fn open_beside_drops_an_unmoved_gap_without_blurring() {
        let mut scene = gap_dragged(false);

        scene.open_beside(view(10), Some(ContentId(3)), false);

        assert!(!scene.resizing());
        assert_eq!(
            scene.focused().map(|tile| tile.content().id),
            Some(ContentId(1))
        );
    }
}
